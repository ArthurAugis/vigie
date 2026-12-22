mod agents;
mod alerts;
mod api;
mod assets;
mod auth;
mod db;
mod public;
mod settings;
mod totp;
mod users;
mod websites;

pub use auth::hash_password;

/// Fallback if the phone is lost. Returns `false` if 2FA was not enabled.
pub async fn disable_totp(config: &HubConfig, username: Option<&str>) -> Result<bool> {
    let db = users::open(config).await?;
    let account = users::select(&db, username).await?;
    users::set_totp_key(&db, account.id, None).await?;
    Ok(account.totp_key.is_some())
}

/// Fallback if a password is lost. Returns the username.
pub async fn set_password(
    config: &HubConfig,
    username: Option<&str>,
    password: &str,
) -> Result<String> {
    let hash = hash_password(password)?;
    let db = users::open(config).await?;
    let account = users::select(&db, username).await?;
    users::set_password(&db, account.id, &hash).await?;
    Ok(account.username)
}

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use axum::{Router, extract::ws::Utf8Bytes, routing::get};
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::{
    net::TcpListener,
    sync::{broadcast, mpsc, oneshot},
};
use tracing::{error, info};
use vigie_common::{
    config::HubConfig,
    protocol::{ErrorLog, HttpResult, HubCommand, ManagedService, SystemMetrics},
};

const PURGE_INTERVAL: Duration = Duration::from_secs(3600);
const MAX_RECENT_ERRORS: usize = 200;

struct Hub {
    config: HubConfig,
    db: SqlitePool,
    sessions: auth::Sessions,
    /// Connected agents. A missing node is offline.
    live: Mutex<HashMap<String, LiveNode>>,
    // ponytail: in memory only, lost on restart; use a table if the history matters.
    errors: Mutex<VecDeque<NodeError>>,
    /// Actions waiting for their `ActionResult`, by `request_id`.
    pending: Mutex<HashMap<String, PendingAction>>,
    /// Proposed TOTP keys, waiting for a first valid code, by account.
    totp_setup: Mutex<HashMap<i64, Vec<u8>>>,
    settings: Mutex<settings::Settings>,
    notifier: alerts::Notifier,
    /// JSON events for the browsers.
    events: broadcast::Sender<Utf8Bytes>,
    next_connection: AtomicU64,
}

struct LiveNode {
    connection: u64,
    agent_version: String,
    commands: mpsc::Sender<HubCommand>,
    status: &'static str,
    latest: Option<Telemetry>,
}

#[derive(Clone, Serialize)]
struct Telemetry {
    /// Clock of the hub: those of the agents may drift.
    timestamp: i64,
    system: SystemMetrics,
    services: Vec<ManagedService>,
    http_results: Vec<HttpResult>,
}

#[derive(Clone, Serialize)]
struct NodeError {
    node_id: String,
    #[serde(flatten)]
    error: ErrorLog,
}

struct PendingAction {
    node_id: String,
    reply: oneshot::Sender<(bool, String)>,
}

/// Messages pushed on `/ws/admin`.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event<'a> {
    Telemetry {
        node_id: &'a str,
        status: &'a str,
        #[serde(flatten)]
        telemetry: &'a Telemetry,
        recent_errors: &'a [ErrorLog],
    },
    NodeStatus {
        node_id: &'a str,
        status: &'a str,
    },
    /// Incident opened or resolved: read `/api/admin/overview` again.
    Incident {
        node_id: &'a str,
        title: &'a str,
        resolved: bool,
    },
}

impl Hub {
    fn live(&self) -> MutexGuard<'_, HashMap<String, LiveNode>> {
        lock(&self.live)
    }

    fn publish(&self, event: &Event) {
        if self.events.receiver_count() == 0 {
            return;
        }
        match serde_json::to_string(event) {
            // Only fails if the last browser has just left.
            Ok(json) => drop(self.events.send(json.into())),
            Err(e) => error!("event cannot be serialized: {e}"),
        }
    }

    fn connection_id(&self) -> u64 {
        self.next_connection.fetch_add(1, Ordering::Relaxed)
    }
}

/// A poisoned lock stays usable: no critical section leaves a partial state.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub async fn run(config: HubConfig) -> Result<()> {
    let listener = TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("listening on {}", config.listen))?;
    serve(config, listener).await
}

pub async fn serve(config: HubConfig, listener: TcpListener) -> Result<()> {
    let db = users::open(&config).await?;
    db::reset_node_status(&db).await?;
    let settings = settings::load(&db, &config).await?;
    let notifier = alerts::Notifier::start()?;
    let hub = Arc::new(Hub {
        config,
        db,
        sessions: auth::Sessions::default(),
        live: Mutex::default(),
        errors: Mutex::default(),
        pending: Mutex::default(),
        totp_setup: Mutex::default(),
        settings: Mutex::new(settings),
        notifier,
        events: broadcast::channel(64).0,
        next_connection: AtomicU64::new(0),
    });
    let engine = alerts::Engine::load(&hub.db).await?;
    tokio::spawn(alerts::run(engine, hub.clone()));
    tokio::spawn(purge_loop(hub.clone()));

    let router = Router::new()
        .route("/ws/agent", get(agents::upgrade))
        .route("/api/public/status", get(public::status))
        .merge(auth::router())
        .merge(api::router(&hub))
        .fallback(assets::serve)
        .with_state(hub);
    info!("hub listening on {}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}

async fn purge_loop(hub: Arc<Hub>) {
    loop {
        let days = lock(&hub.settings).retention_days;
        let cutoff = unix_now() - i64::from(days) * 86_400;
        // A service stopped long ago but still reported by its agent is kept.
        let reported: HashSet<String> = hub
            .live()
            .iter()
            .filter_map(|(node, live)| Some((node, live.latest.as_ref()?)))
            .flat_map(|(node, latest)| db::service_rows(node, latest))
            .map(|row| row.id)
            .collect();
        match db::purge(&hub.db, cutoff, &reported).await {
            Ok(0) => {}
            Ok(rows) => info!("purge: {rows} measurements deleted"),
            Err(e) => error!("purge: {e}"),
        }
        tokio::time::sleep(PURGE_INTERVAL).await;
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 256 random bits in hexadecimal.
fn random_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
