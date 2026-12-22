//! Login and sessions of the administrators.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, ensure};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{
        HeaderMap, StatusCode,
        header::{COOKIE, SET_COOKIE},
    },
    middleware::Next,
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Semaphore, SemaphorePermit};
use tracing::warn;

use crate::{Hub, api::ApiError, lock, random_id, totp, unix_now, users};

const COOKIE_NAME: &str = "vigie_session";
const SESSION_TTL: Duration = Duration::from_secs(7 * 86_400);
const LOGIN_QUEUE_TIMEOUT: Duration = Duration::from_secs(5);
const FAILURE_DELAY: Duration = Duration::from_millis(250);

/// Account behind a request, once its session has been checked.
#[derive(Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub session: String,
}

struct SessionEntry {
    user: i64,
    expires: Instant,
}

// ponytail: in memory, a hub restart logs everyone out.
pub struct Sessions {
    entries: Mutex<HashMap<String, SessionEntry>>,
    /// One verification at a time: Argon2 takes 19 MB, and this limits brute force.
    // ponytail: global limit; per IP address if a third party saturates the login.
    login: Semaphore,
    /// Last accepted TOTP period, by account: a code only works once.
    last_totp_step: Mutex<HashMap<i64, u64>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            login: Semaphore::new(1),
            last_totp_step: Mutex::default(),
        }
    }
}

impl Sessions {
    fn create(&self, user: i64) -> Result<String, ApiError> {
        let id = random_id().map_err(ApiError::internal)?;
        let now = Instant::now();
        let mut sessions = lock(&self.entries);
        sessions.retain(|_, session| session.expires > now);
        let expires = now + SESSION_TTL;
        sessions.insert(id.clone(), SessionEntry { user, expires });
        Ok(id)
    }

    pub fn accept_code(&self, user: i64, key: &[u8], code: &str) -> bool {
        let mut last = lock(&self.last_totp_step);
        match totp::matching_step(key, code, unix_now()) {
            Some(step) if last.get(&user).is_none_or(|last| step > *last) => {
                last.insert(user, step);
                true
            }
            _ => false,
        }
    }

    pub fn user(&self, id: &str) -> Option<i64> {
        lock(&self.entries)
            .get(id)
            .filter(|session| session.expires > Instant::now())
            .map(|session| session.user)
    }

    /// Logs an account out everywhere, except from the session `keep`.
    pub fn revoke(&self, user: i64, keep: Option<&str>) {
        lock(&self.entries).retain(|id, session| session.user != user || keep == Some(id.as_str()));
    }
}

pub fn router() -> Router<Arc<Hub>> {
    Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
}

/// Applied to the whole admin router.
pub async fn require_admin(
    State(hub): State<Arc<Hub>>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let session = session_cookie(request.headers()).ok_or_else(unauthorized)?;
    let user = CurrentUser {
        id: hub.sessions.user(session).ok_or_else(unauthorized)?,
        session: session.to_owned(),
    };
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
}

pub fn unauthorized() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "authentication required")
}

fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE_NAME).then_some(value))
}

fn cookie(value: &str, max_age: u64) -> [(axum::http::HeaderName, String); 1] {
    // `Secure`: browsers also accept it on http://localhost.
    let cookie = format!(
        "{COOKIE_NAME}={value}; Path=/; Max-Age={max_age}; HttpOnly; Secure; SameSite=Strict"
    );
    [(SET_COOKIE, cookie)]
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    /// 2FA code, if enabled.
    code: Option<String>,
}

async fn login(
    State(hub): State<Arc<Hub>>,
    Json(credentials): Json<Credentials>,
) -> Result<Response, ApiError> {
    let _permit = queue(&hub).await?;
    let account = users::by_name(&hub.db, credentials.username.trim()).await?;
    // Checked even if the username is wrong: the response time reveals nothing.
    let hash = account
        .as_ref()
        .map_or(&hub.config.admin_password_hash, |a| &a.password_hash);
    let password_ok = verify(credentials.password, hash.clone()).await?;
    let Some(account) = account.filter(|_| password_ok) else {
        warn!("failed administrator login");
        tokio::time::sleep(FAILURE_DELAY).await;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid credentials",
        ));
    };
    if let Some(key) = &account.totp_key {
        let key = totp::from_hex(key)?;
        let Some(code) = &credentials.code else {
            let body = json!({ "error": "verification code required", "totp_required": true });
            return Ok((StatusCode::UNAUTHORIZED, Json(body)).into_response());
        };
        if !hub.sessions.accept_code(account.id, &key, code) {
            warn!("2FA code rejected");
            tokio::time::sleep(FAILURE_DELAY).await;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid verification code",
            ));
        }
    }
    let id = hub.sessions.create(account.id)?;
    Ok((StatusCode::NO_CONTENT, cookie(&id, SESSION_TTL.as_secs())).into_response())
}

async fn queue(hub: &Hub) -> Result<SemaphorePermit<'_>, ApiError> {
    tokio::time::timeout(LOGIN_QUEUE_TIMEOUT, hub.sessions.login.acquire())
        .await
        .map_err(|_| ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too many attempts"))?
        .map_err(ApiError::internal)
}

async fn verify(password: String, hash: String) -> Result<bool, ApiError> {
    tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .map_err(ApiError::internal)
}

/// Before a sensitive change: a stolen session is not enough.
pub async fn confirm_password(hub: &Hub, user: i64, password: String) -> Result<(), ApiError> {
    let _permit = queue(hub).await?;
    let account = users::by_id(&hub.db, user).await?;
    if verify(password, account.password_hash).await? {
        return Ok(());
    }
    tokio::time::sleep(FAILURE_DELAY).await;
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "your current password is incorrect",
    ))
}

/// Hash of a new password.
pub async fn hash(hub: &Hub, password: String) -> Result<String, ApiError> {
    let _permit = queue(hub).await?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, format!("password: {e}")))
}

async fn logout(State(hub): State<Arc<Hub>>, headers: HeaderMap) -> impl IntoResponse {
    if let Some(id) = session_cookie(&headers) {
        lock(&hub.sessions.entries).remove(id);
    }
    (StatusCode::NO_CONTENT, cookie("", 0))
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// Argon2id hash in PHC format, for `admin_password_hash`.
pub fn hash_password(password: &str) -> Result<String> {
    ensure!(password.chars().count() >= 12, "at least 12 characters");
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|e| anyhow!("argon2: {e}"))
}
