//! Websites added in the panel. The agent of the chosen server probes them.

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use sqlx::{SqliteConnection, SqlitePool};
use url::Url;
use vigie_common::{
    config::check_url,
    protocol::{HubCommand, Website},
};

use crate::{Hub, api::ApiError, auth::CurrentUser, unix_now, visibility};

const MAX_URL_CHARS: usize = 500;

pub async fn list(db: &SqlitePool, node: &str) -> sqlx::Result<Vec<Website>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT name, url FROM websites WHERE node_id = ? ORDER BY name")
            .bind(node)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(name, url)| Website { name, url })
        .collect())
}

/// An offline agent receives the list when it comes back.
pub async fn push(hub: &Hub, node: &str) -> sqlx::Result<()> {
    let websites = list(&hub.db, node).await?;
    let commands = hub.live().get(node).map(|live| live.commands.clone());
    if let Some(commands) = commands {
        // Fails if the agent has just left.
        let _ = commands.send(HubCommand::SetWebsites { websites }).await;
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message)
}

/// `https://` is implied: people type `example.com`.
fn parse(raw: &str) -> Result<Url, ApiError> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().count() > MAX_URL_CHARS {
        return Err(invalid("address: between 1 and 500 characters"));
    }
    let url = if raw.contains("://") {
        Url::parse(raw)
    } else {
        Url::parse(&format!("https://{raw}"))
    };
    let url = url.map_err(|e| invalid(format!("invalid address: {e}")))?;
    check_url(&url).map_err(|e| invalid(format!("invalid address: {e}")))?;
    Ok(url)
}

/// Without the scheme and the parameters: `example.com/shop`.
fn name(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    let port = url
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    format!("{host}{port}{}", url.path().trim_end_matches('/'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWebsite {
    node_id: String,
    url: String,
    /// Only seen by the account that adds it.
    #[serde(default)]
    is_private: bool,
}

/// Someone else's private website is not revealed by a refusal: another name is chosen.
async fn free_name(
    db: &SqlitePool,
    node: &str,
    base: &str,
    user: i64,
) -> sqlx::Result<Option<String>> {
    let mut name = base.to_owned();
    for copy in 2.. {
        let owner: Option<Option<i64>> =
            sqlx::query_scalar("SELECT owner_id FROM websites WHERE node_id = ? AND name = ?")
                .bind(node)
                .bind(&name)
                .fetch_optional(db)
                .await?;
        match owner {
            None => return Ok(Some(name)),
            Some(Some(owner)) if owner != user => name = format!("{base} ({copy})"),
            Some(_) => break,
        }
    }
    Ok(None)
}

pub async fn create(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Json(request): Json<NewWebsite>,
) -> Result<StatusCode, ApiError> {
    let node = &request.node_id;
    let url = parse(&request.url)?;
    let name = name(&url);
    let already = || ApiError::new(StatusCode::CONFLICT, "this website is already monitored");

    let known: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE id = ?")
        .bind(node)
        .fetch_optional(&hub.db)
        .await?;
    if known.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "unknown server"));
    }
    if let Some(live) = hub.live().get(node) {
        if live.agent_version.starts_with("0.1.") {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "the agent of this server is too old: update it first",
            ));
        }
        // Declared under the same name in `agent.toml`.
        if live
            .latest
            .iter()
            .flat_map(|latest| &latest.http_results)
            .any(|check| !check.managed && check.name == name)
        {
            return Err(already());
        }
    }

    let Some(name) = free_name(&hub.db, node, &name, user.id).await? else {
        return Err(already());
    };
    let id = format!("{node}:http:{name}");
    let owner = request.is_private.then_some(user.id);

    let mut tx = hub.db.begin().await?;
    let added = sqlx::query(
        "INSERT INTO websites (node_id, name, url, owner_id, created_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(node)
    .bind(&name)
    .bind(url.as_str())
    .bind(owner)
    .bind(unix_now())
    .execute(&mut *tx)
    .await?;
    if added.rows_affected() == 0 {
        return Err(already());
    }
    // Visible at once; the first reading replaces the `pending` status.
    sqlx::query(
        "INSERT INTO monitored_services (id, node_id, kind, name, status, meta_json, updated_at)
         VALUES (?1 || ':http:' || ?2, ?1, 'http', ?2, 'pending', '{}', ?3)
         ON CONFLICT(id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at",
    )
    .bind(node)
    .bind(&name)
    .bind(unix_now())
    .execute(&mut *tx)
    .await?;
    // A private website is there to be followed.
    if request.is_private {
        follow(&mut tx, user.id, &id, true).await?;
    }
    tx.commit().await?;
    // Before the agent hears about it: its first reading must already be private.
    hub.set_owner(id, owner);
    push(&hub, node).await?;
    Ok(StatusCode::CREATED)
}

/// Adds a service to the status page of a user, or removes it.
pub async fn follow(
    db: &mut SqliteConnection,
    user: i64,
    service: &str,
    followed: bool,
) -> sqlx::Result<()> {
    let query = if followed {
        "INSERT INTO followed_services (user_id, service_id) VALUES (?, ?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM followed_services WHERE user_id = ? AND service_id = ?"
    };
    sqlx::query(query)
        .bind(user)
        .bind(service)
        .execute(db)
        .await?;
    Ok(())
}

async fn forget(db: &mut SqliteConnection, id: &str) -> sqlx::Result<()> {
    for query in [
        "DELETE FROM incidents WHERE service_id = ?",
        "DELETE FROM monitored_services WHERE id = ?",
    ] {
        sqlx::query(query).bind(id).execute(&mut *db).await?;
    }
    Ok(())
}

/// Deletes the private websites of an account, and returns the servers to notify.
pub async fn delete_owned(db: &mut SqliteConnection, user: i64) -> sqlx::Result<Vec<String>> {
    let owned: Vec<(String, String)> = sqlx::query_as(
        "DELETE FROM websites WHERE owner_id = ? RETURNING node_id, node_id || ':http:' || name",
    )
    .bind(user)
    .fetch_all(&mut *db)
    .await?;
    let mut nodes = Vec::new();
    for (node, id) in owned {
        forget(db, &id).await?;
        nodes.push(node);
    }
    nodes.dedup();
    Ok(nodes)
}

/// Stops the monitoring and forgets the history of the website.
pub async fn delete(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    visibility::check(&hub.db, user.id, &id).await?;
    let mut tx = hub.db.begin().await?;
    let node: Option<String> = sqlx::query_scalar(
        "DELETE FROM websites WHERE node_id || ':http:' || name = ? RETURNING node_id",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(node) = node else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "unknown website, or declared in agent.toml",
        ));
    };
    forget(&mut tx, &id).await?;
    tx.commit().await?;
    push(&hub, &node).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let named = |raw| parse(raw).ok().map(|url| (name(&url), url.to_string()));
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(
            named(" example.com "),
            pair("example.com", "https://example.com/")
        );
        assert_eq!(
            named("http://example.com:81/shop/?key=1"),
            pair("example.com:81/shop", "http://example.com:81/shop/?key=1")
        );
        assert_eq!(
            named("tcp://10.0.0.1:25565"),
            pair("10.0.0.1:25565", "tcp://10.0.0.1:25565")
        );
        for bad in [
            "",
            "https://",
            "ftp://example.com",
            "tcp://example.com",
            "https://user:secret@example.com",
        ] {
            assert!(named(bad).is_none(), "{bad}");
        }
    }
}
