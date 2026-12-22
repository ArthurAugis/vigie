//! Websites added in the panel. The agent of the chosen server probes them.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use sqlx::SqlitePool;
use url::Url;
use vigie_common::{
    config::check_url,
    protocol::{HubCommand, Website},
};

use crate::{Hub, api::ApiError, unix_now};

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
async fn push(hub: &Hub, node: &str) -> sqlx::Result<()> {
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
}

pub async fn create(
    State(hub): State<Arc<Hub>>,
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
            .any(|check| check.name == name)
        {
            return Err(already());
        }
    }

    let mut tx = hub.db.begin().await?;
    let added = sqlx::query("INSERT INTO websites VALUES (?, ?, ?) ON CONFLICT DO NOTHING")
        .bind(node)
        .bind(&name)
        .bind(url.as_str())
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
    tx.commit().await?;
    push(&hub, node).await?;
    Ok(StatusCode::CREATED)
}

/// Stops the monitoring and forgets the history of the website.
pub async fn delete(
    State(hub): State<Arc<Hub>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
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
    for query in [
        "DELETE FROM incidents WHERE service_id = ?",
        "DELETE FROM monitored_services WHERE id = ?",
    ] {
        sqlx::query(query).bind(&id).execute(&mut *tx).await?;
    }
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
