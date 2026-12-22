use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result};
use sqlx::{
    FromRow, SqliteConnection, SqlitePool,
    sqlite::{
        SqliteAutoVacuum, SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions,
        SqliteSynchronous,
    },
};

use crate::{Telemetry, unix_now};

pub async fn open(path: &Path) -> Result<SqlitePool> {
    create_private(path).with_context(|| format!("creating {}", path.display()))?;
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .auto_vacuum(SqliteAutoVacuum::Incremental);
    let db = SqlitePoolOptions::new()
        .max_connections(3)
        .connect_with(options)
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    sqlx::migrate!("../../migrations")
        // The installer goes back to the previous version if an update does not start.
        .set_ignore_missing(true)
        .run(&db)
        .await
        .context("migrations")?;
    Ok(db)
}

/// The database contains the 2FA keys: readable by its owner only. `SQLite` reuses these
/// permissions for its `-wal` and `-shm` files.
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map(drop)
}

/// No agent is connected yet when the hub starts.
pub async fn reset_node_status(db: &SqlitePool) -> sqlx::Result<()> {
    sqlx::query("UPDATE nodes SET status = 'offline'")
        .execute(db)
        .await?;
    Ok(())
}

pub async fn setting(db: &SqlitePool, key: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT value FROM admin_config WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
}

/// An empty value removes the setting.
pub async fn set_setting(db: &SqlitePool, key: &str, value: &str) -> sqlx::Result<()> {
    if value.is_empty() {
        sqlx::query("DELETE FROM admin_config WHERE key = ?")
            .bind(key)
            .execute(db)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO admin_config VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    }
    Ok(())
}

pub async fn upsert_node(
    db: &SqlitePool,
    id: &str,
    hostname: &str,
    os_info: &str,
) -> sqlx::Result<()> {
    let now = unix_now();
    sqlx::query(
        "INSERT INTO nodes (id, name, hostname, os_info, status, last_seen_at, created_at)
         VALUES (?1, ?1, ?2, ?3, 'online', ?4, ?4)
         ON CONFLICT(id) DO UPDATE SET hostname = excluded.hostname, os_info = excluded.os_info,
             status = excluded.status, last_seen_at = excluded.last_seen_at",
    )
    .bind(id)
    .bind(hostname)
    .bind(os_info)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_node_status(
    db: &mut SqliteConnection,
    id: &str,
    status: &str,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE nodes SET status = ?, last_seen_at = ? WHERE id = ?")
        .bind(status)
        .bind(unix_now())
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn insert_metrics(
    db: &mut SqliteConnection,
    node: &str,
    telemetry: &Telemetry,
) -> sqlx::Result<()> {
    let system = &telemetry.system;
    let disk_used: u64 = system.disks.iter().map(|d| d.used).sum();
    let disk_total: u64 = system.disks.iter().map(|d| d.total).sum();
    sqlx::query(
        "INSERT INTO metrics_history (node_id, ts, cpu_percent, ram_used_bytes, ram_total_bytes,
             disk_used_bytes, disk_total_bytes, net_rx_bytes, net_tx_bytes)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(node)
    .bind(telemetry.timestamp)
    .bind(system.cpu_percent)
    .bind(signed(system.ram_used))
    .bind(signed(system.ram_total))
    .bind(signed(disk_used))
    .bind(signed(disk_total))
    .bind(signed(system.net_rx))
    .bind(signed(system.net_tx))
    .execute(db)
    .await?;
    Ok(())
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// State of a service as stored in the database.
#[derive(Clone, PartialEq, FromRow)]
pub struct ServiceRow {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub meta_json: String,
}

pub fn service_rows(node: &str, telemetry: &Telemetry) -> Vec<ServiceRow> {
    let services = telemetry.services.iter().map(|service| {
        let kind = service.kind.as_str();
        ServiceRow {
            id: format!("{node}:{kind}:{}", service.id),
            kind: kind.to_owned(),
            name: service.name.clone(),
            status: service.status.as_str().to_owned(),
            meta_json: "{}".to_owned(),
        }
    });
    let checks = telemetry.http_results.iter().map(|check| ServiceRow {
        id: format!("{node}:http:{}", check.name),
        kind: "http".to_owned(),
        name: check.name.clone(),
        status: if check.ok { "running" } else { "errored" }.to_owned(),
        meta_json: serde_json::json!({ "url": check.url }).to_string(),
    });
    services.chain(checks).collect()
}

pub async fn node_services(db: &SqlitePool, node: &str) -> sqlx::Result<Vec<ServiceRow>> {
    sqlx::query_as(
        "SELECT id, kind, name, status, meta_json FROM monitored_services WHERE node_id = ?",
    )
    .bind(node)
    .fetch_all(db)
    .await
}

/// Preserves `is_public` and `public_label`, set by the administrator.
pub async fn upsert_service(
    db: &mut SqliteConnection,
    node: &str,
    row: &ServiceRow,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO monitored_services (id, node_id, kind, name, status, meta_json, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, status = excluded.status,
             meta_json = excluded.meta_json, updated_at = excluded.updated_at",
    )
    .bind(&row.id)
    .bind(node)
    .bind(&row.kind)
    .bind(&row.name)
    .bind(&row.status)
    .bind(&row.meta_json)
    .bind(unix_now())
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes a service and its incidents, unless the administrator has configured it.
/// To be called in a transaction.
pub async fn delete_unconfigured(db: &mut SqliteConnection, id: &str) -> sqlx::Result<()> {
    // Otherwise `ON DELETE SET NULL` would turn them into incidents of the whole node.
    sqlx::query(
        "DELETE FROM incidents WHERE service_id = (SELECT id FROM monitored_services
             WHERE id = ? AND is_public = 0 AND public_label IS NULL
             AND id NOT IN (SELECT service_id FROM followed_services))",
    )
    .bind(id)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM monitored_services WHERE id = ? AND is_public = 0 AND public_label IS NULL
             AND id NOT IN (SELECT service_id FROM followed_services)",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes measurements older than `cutoff`, as well as services gone since
/// then and never configured. Returns the number of measurements deleted.
pub async fn purge(db: &SqlitePool, cutoff: i64, reported: &HashSet<String>) -> sqlx::Result<u64> {
    // Going through `nodes` makes the (node_id, ts) index usable.
    let deleted = sqlx::query(
        "DELETE FROM metrics_history WHERE node_id IN (SELECT id FROM nodes) AND ts < ?",
    )
    .bind(cutoff)
    .execute(db)
    .await?
    .rows_affected();

    let stale: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM monitored_services
         WHERE updated_at < ? AND is_public = 0 AND public_label IS NULL
             AND id NOT IN (SELECT service_id FROM followed_services)",
    )
    .bind(cutoff)
    .fetch_all(db)
    .await?;
    for id in stale.iter().filter(|id| !reported.contains(*id)) {
        let mut tx = db.begin().await?;
        delete_unconfigured(&mut tx, id).await?;
        tx.commit().await?;
    }
    sqlx::query("PRAGMA incremental_vacuum").execute(db).await?;
    Ok(deleted)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// New database in a temporary folder, one per test.
    pub async fn temporary(name: &str) -> SqlitePool {
        let dir = std::env::temp_dir().join(format!("vigie-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        open(&dir.join("vigie.db")).await.unwrap()
    }

    #[tokio::test]
    async fn purge_keeps_recent_reported_and_configured() {
        let db = temporary("purge").await;
        upsert_node(&db, "n", "h", "os").await.unwrap();
        for ts in [10, 20, 100] {
            sqlx::query("INSERT INTO metrics_history VALUES (NULL, 'n', ?, 0, 0, 0, 0, 0, 0, 0)")
                .bind(ts)
                .execute(&db)
                .await
                .unwrap();
        }
        for (id, public, updated) in [
            ("old", 0, 10),
            ("reported", 0, 10),
            ("public", 1, 10),
            ("recent", 0, 100),
        ] {
            sqlx::query("INSERT INTO monitored_services VALUES (?, 'n', 'pm2', 'x', 'stopped', ?, NULL, '{}', ?)")
                .bind(id).bind(public).bind(updated).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO incidents VALUES (NULL, ?, 'n', 'critical', 't', NULL, 1, 2)")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }

        let mut tx = db.begin().await.unwrap();
        delete_unconfigured(&mut tx, "public").await.unwrap();
        tx.commit().await.unwrap();

        let reported = HashSet::from(["reported".to_owned()]);
        assert_eq!(purge(&db, 50, &reported).await.unwrap(), 2);
        let left: Vec<String> = sqlx::query_scalar("SELECT id FROM monitored_services ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(left, ["public", "recent", "reported"]);
        let orphans: i64 =
            sqlx::query_scalar("SELECT count(*) FROM incidents WHERE service_id IS NULL")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(orphans, 0);
    }
}
