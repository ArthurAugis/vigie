//! Administrator login and sessions.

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
use tokio::sync::Semaphore;
use tracing::warn;

use crate::{Hub, api::ApiError, lock, random_id, totp, unix_now};

const COOKIE_NAME: &str = "vigie_session";
const SESSION_TTL: Duration = Duration::from_secs(7 * 86_400);
const LOGIN_QUEUE_TIMEOUT: Duration = Duration::from_secs(5);
const FAILURE_DELAY: Duration = Duration::from_millis(250);

// ponytail: in memory, a hub restart logs the administrator out.
pub struct Sessions {
    expirations: Mutex<HashMap<String, Instant>>,
    /// One verification at a time: Argon2 takes 19 MB, and this limits brute force.
    // ponytail: global limit; per IP address if a third party saturates the login.
    login: Semaphore,
    /// Last accepted TOTP period: a code only works once.
    last_totp_step: Mutex<u64>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            expirations: Mutex::default(),
            login: Semaphore::new(1),
            last_totp_step: Mutex::default(),
        }
    }
}

impl Sessions {
    fn create(&self) -> Result<String, ApiError> {
        let id = random_id().map_err(ApiError::internal)?;
        let now = Instant::now();
        let mut sessions = lock(&self.expirations);
        sessions.retain(|_, expires| *expires > now);
        sessions.insert(id.clone(), now + SESSION_TTL);
        Ok(id)
    }

    pub fn accept_code(&self, key: &[u8], code: &str) -> bool {
        let mut last = lock(&self.last_totp_step);
        match totp::matching_step(key, code, unix_now()) {
            Some(step) if step > *last => {
                *last = step;
                true
            }
            _ => false,
        }
    }

    fn is_valid(&self, id: &str) -> bool {
        lock(&self.expirations)
            .get(id)
            .is_some_and(|expires| *expires > Instant::now())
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
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    match session_cookie(request.headers()) {
        Some(id) if hub.sessions.is_valid(id) => Ok(next.run(request).await),
        _ => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "authentication required",
        )),
    }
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
    let _permit = tokio::time::timeout(LOGIN_QUEUE_TIMEOUT, hub.sessions.login.acquire())
        .await
        .map_err(|_| ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too many attempts"))?
        .map_err(ApiError::internal)?;

    let hash = hub.config.admin_password_hash.clone();
    let password = credentials.password;
    // Checked even if the username is wrong: the response time reveals nothing.
    let password_ok = tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .map_err(ApiError::internal)?;
    if !password_ok || credentials.username != hub.config.admin_user {
        warn!("failed administrator login");
        tokio::time::sleep(FAILURE_DELAY).await;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid credentials",
        ));
    }
    if let Some(key) = totp::key(&hub.db).await? {
        let Some(code) = &credentials.code else {
            let body = json!({ "error": "verification code required", "totp_required": true });
            return Ok((StatusCode::UNAUTHORIZED, Json(body)).into_response());
        };
        if !hub.sessions.accept_code(&key, code) {
            warn!("2FA code rejected");
            tokio::time::sleep(FAILURE_DELAY).await;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid verification code",
            ));
        }
    }
    let id = hub.sessions.create()?;
    Ok((StatusCode::NO_CONTENT, cookie(&id, SESSION_TTL.as_secs())).into_response())
}

async fn logout(State(hub): State<Arc<Hub>>, headers: HeaderMap) -> impl IntoResponse {
    if let Some(id) = session_cookie(&headers) {
        lock(&hub.sessions.expirations).remove(id);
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
