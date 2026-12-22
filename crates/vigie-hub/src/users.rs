//! Accounts of the administration panel. They all have the same rights.

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use tracing::info;
use vigie_common::config::HubConfig;

use crate::{
    Hub,
    api::ApiError,
    auth::{self, CurrentUser},
    db, unix_now, websites,
};

const MAX_USERNAME_CHARS: usize = 64;

/// What the panel shows about an account.
#[derive(Serialize, FromRow)]
pub struct User {
    id: i64,
    username: String,
    totp_enabled: bool,
    created_at: i64,
}

#[derive(FromRow)]
pub struct Account {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub totp_key: Option<String>,
}

/// Creates the first account from `hub.toml`, with its 2FA key from before version 0.2.
pub async fn import(db: &SqlitePool, config: &HubConfig) -> sqlx::Result<()> {
    const OLD_TOTP_KEY: &str = "totp_key";
    let mut tx = db.begin().await?;
    let created = sqlx::query(
        "INSERT INTO users (username, password_hash, totp_key, created_at)
         SELECT ?1, ?2, (SELECT value FROM admin_config WHERE key = ?3), ?4
         WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(&config.admin_user)
    .bind(&config.admin_password_hash)
    .bind(OLD_TOTP_KEY)
    .bind(unix_now())
    .execute(&mut *tx)
    .await?;
    if created.rows_affected() > 0 {
        sqlx::query("DELETE FROM admin_config WHERE key = ?")
            .bind(OLD_TOTP_KEY)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub async fn list(db: &SqlitePool) -> sqlx::Result<Vec<User>> {
    sqlx::query_as(
        "SELECT id, username, totp_key IS NOT NULL AS totp_enabled, created_at
         FROM users ORDER BY username",
    )
    .fetch_all(db)
    .await
}

pub async fn by_name(db: &SqlitePool, username: &str) -> sqlx::Result<Option<Account>> {
    sqlx::query_as("SELECT id, username, password_hash, totp_key FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(db)
        .await
}

pub async fn by_id(db: &SqlitePool, id: i64) -> Result<Account, ApiError> {
    sqlx::query_as("SELECT id, username, password_hash, totp_key FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        // Deleted between the session check and now.
        .ok_or_else(auth::unauthorized)
}

pub async fn set_totp_key(db: &SqlitePool, id: i64, key: Option<&str>) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET totp_key = ? WHERE id = ?")
        .bind(key)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_password(db: &SqlitePool, id: i64, hash: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

fn invalid(message: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message)
}

fn valid_username(raw: &str) -> Result<&str, ApiError> {
    let username = raw.trim();
    let length = username.chars().count();
    if length == 0 || length > MAX_USERNAME_CHARS || username.chars().any(char::is_control) {
        return Err(invalid("username: between 1 and 64 characters"));
    }
    Ok(username)
}

fn name_taken(e: sqlx::Error) -> ApiError {
    match e {
        sqlx::Error::Database(e) if e.is_unique_violation() => {
            ApiError::new(StatusCode::CONFLICT, "this username is already taken")
        }
        e => e.into(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewUser {
    username: String,
    password: String,
    /// Password of the person creating the account: a stolen session is not enough.
    current_password: String,
}

pub async fn create(
    State(hub): State<Arc<Hub>>,
    Extension(current): Extension<CurrentUser>,
    Json(request): Json<NewUser>,
) -> Result<StatusCode, ApiError> {
    let username = valid_username(&request.username)?;
    auth::confirm_password(&hub, current.id, request.current_password).await?;
    let hash = auth::hash(&hub, request.password).await?;
    sqlx::query("INSERT INTO users (username, password_hash, created_at) VALUES (?, ?, ?)")
        .bind(username)
        .bind(hash)
        .bind(unix_now())
        .execute(&hub.db)
        .await
        .map_err(name_taken)?;
    info!("account created: {username}");
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountUpdate {
    username: String,
    new_password: Option<String>,
    current_password: String,
}

/// Own account only.
pub async fn update(
    State(hub): State<Arc<Hub>>,
    Extension(current): Extension<CurrentUser>,
    Json(request): Json<AccountUpdate>,
) -> Result<StatusCode, ApiError> {
    let username = valid_username(&request.username)?;
    auth::confirm_password(&hub, current.id, request.current_password).await?;
    let hash = match request.new_password {
        Some(password) => Some(auth::hash(&hub, password).await?),
        None => None,
    };
    sqlx::query(
        "UPDATE users SET username = ?, password_hash = coalesce(?, password_hash) WHERE id = ?",
    )
    .bind(username)
    .bind(&hash)
    .bind(current.id)
    .execute(&hub.db)
    .await
    .map_err(name_taken)?;
    if hash.is_some() {
        hub.sessions.revoke(current.id, Some(&current.session));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete(
    State(hub): State<Arc<Hub>>,
    Extension(current): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if id == current.id {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "you cannot delete your own account",
        ));
    }
    let mut tx = hub.db.begin().await?;
    let nodes = websites::delete_owned(&mut tx, id).await?;
    // Two administrators deleting each other at the same time: one account must remain.
    let deleted =
        sqlx::query("DELETE FROM users WHERE id = ? AND (SELECT count(*) FROM users) > 1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "unknown account"));
    }
    tx.commit().await?;
    hub.sessions.revoke(id, None);
    info!("account deleted: {id}");
    for node in nodes {
        websites::push(&hub, &node).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Account targeted by a command: optional if there is only one.
pub async fn select(db: &SqlitePool, username: Option<&str>) -> anyhow::Result<Account> {
    if let Some(username) = username {
        return by_name(db, username)
            .await?
            .ok_or_else(|| anyhow::anyhow!("unknown account: {username}"));
    }
    let mut accounts: Vec<Account> =
        sqlx::query_as("SELECT id, username, password_hash, totp_key FROM users")
            .fetch_all(db)
            .await?;
    match (accounts.pop(), accounts.is_empty()) {
        (Some(account), true) => Ok(account),
        _ => anyhow::bail!("several accounts exist: specify the username"),
    }
}

pub async fn open(config: &HubConfig) -> anyhow::Result<SqlitePool> {
    let db = db::open(&config.database).await?;
    import(&db, config).await?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_account_is_imported_once_with_its_2fa_key() {
        let db = db::tests::temporary("import").await;
        db::set_setting(&db, "totp_key", "0a0b").await.unwrap();
        let config = |user: &str| {
            HubConfig::parse(&format!(
                "[hub]\nagent_token = \"0123456789abcdef\"\nadmin_user = \"{user}\"\nadmin_password_hash = \"$argon2id$x\""
            ))
            .unwrap()
        };
        import(&db, &config("Arthur")).await.unwrap();
        import(&db, &config("intruder")).await.unwrap();
        let account = select(&db, None).await.unwrap();
        assert_eq!(account.username, "Arthur");
        assert_eq!(account.totp_key.as_deref(), Some("0a0b"));
        assert!(db::setting(&db, "totp_key").await.unwrap().is_none());
        assert!(by_name(&db, "arthur").await.unwrap().is_some());
    }
}
