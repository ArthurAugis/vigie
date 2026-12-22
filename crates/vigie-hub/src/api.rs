//! Administration API.

use std::{fmt::Display, sync::Arc, time::Duration};

use axum::{
    Extension, Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    middleware::from_fn_with_state,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::FromRow;
use tokio::{
    sync::{broadcast, oneshot},
    time::timeout,
};
use tracing::error;
use vigie_common::protocol::{AllowedAction, HubCommand, ServiceKind};

use crate::{
    Hub, NodeError, PendingAction, Telemetry,
    auth::{self, CurrentUser},
    db, layout, lock, public, random_id, settings, totp, unix_now,
    users::{self, User},
    visibility, websites,
};

/// Longer than the agent's timeouts: 30 s per PM2 command, and it chains two.
const ACTION_TIMEOUT: Duration = Duration::from_secs(75);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_LABEL_CHARS: usize = 100;
const MAX_MAINTENANCE_CHARS: usize = 500;
/// Key of the maintenance message in `admin_config`.
pub const MAINTENANCE: &str = "maintenance";

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    /// The cause goes to the log, not to the client.
    pub fn internal(cause: impl Display) -> Self {
        error!("internal error: {cause}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::internal(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

pub fn router(hub: &Arc<Hub>) -> Router<Arc<Hub>> {
    Router::new()
        .route("/api/admin/overview", get(overview))
        .route("/api/admin/nodes/{id}", delete(delete_node))
        .route("/api/admin/nodes/{id}/metrics", get(metrics))
        .route("/api/admin/services/{id}", patch(update_service))
        .route("/api/admin/services/{id}/action", post(service_action))
        .route("/api/admin/status", get(public::personal))
        .route(
            "/api/admin/layouts/{page}",
            get(layout::show).put(layout::update),
        )
        .route("/api/admin/websites", post(websites::create))
        .route("/api/admin/websites/{id}", delete(websites::delete))
        .route("/api/admin/users", post(users::create))
        .route("/api/admin/users/{id}", delete(users::delete))
        .route("/api/admin/account", put(users::update))
        .route("/api/admin/settings", put(settings::update))
        .route("/api/admin/agent-token", get(agent_token))
        .route("/api/admin/maintenance", put(set_maintenance))
        .route("/api/admin/alerts/test", post(test_alert))
        .route("/api/admin/totp/setup", post(totp_setup))
        .route("/api/admin/totp/enable", post(totp_enable))
        .route("/api/admin/totp/disable", post(totp_disable))
        .route("/ws/admin", get(events))
        .route_layer(from_fn_with_state(hub.clone(), auth::require_admin))
}

#[derive(Serialize, FromRow)]
struct Node {
    id: String,
    name: String,
    hostname: String,
    os_info: String,
    last_seen_at: i64,
    created_at: i64,
    #[sqlx(skip)]
    status: &'static str,
    #[sqlx(skip)]
    latest: Option<Telemetry>,
}

#[derive(Serialize, FromRow)]
struct Service {
    id: String,
    node_id: String,
    kind: String,
    name: String,
    status: String,
    is_public: bool,
    public_label: Option<String>,
    updated_at: i64,
    /// Website added in the panel, hence removable.
    is_removable: bool,
    /// Only seen by the reader.
    is_private: bool,
    /// On the status page of the reader.
    is_followed: bool,
}

#[derive(Serialize, FromRow)]
struct Incident {
    id: i64,
    service_id: Option<String>,
    node_id: Option<String>,
    severity: String,
    title: String,
    details: Option<String>,
    started_at: i64,
}

#[derive(Serialize)]
struct Overview {
    /// `latest` carries the live measurements, services included.
    nodes: Vec<Node>,
    services: Vec<Service>,
    incidents: Vec<Incident>,
    recent_errors: Vec<NodeError>,
    maintenance: Option<String>,
    settings: settings::Visible,
    /// Account of the reader, among `users`.
    user_id: i64,
    users: Vec<User>,
}

async fn overview(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Json<Overview>, ApiError> {
    let mut nodes: Vec<Node> = sqlx::query_as(
        "SELECT id, name, hostname, os_info, last_seen_at, created_at FROM nodes ORDER BY name",
    )
    .fetch_all(&hub.db)
    .await?;
    // The private websites of the others are left out, with their incidents.
    let services = sqlx::query_as(
        "SELECT s.id, s.node_id, s.kind, s.name, s.status, s.is_public, s.public_label,
             s.updated_at, w.name IS NOT NULL AS is_removable,
             w.owner_id IS NOT NULL AS is_private, f.user_id IS NOT NULL AS is_followed
         FROM monitored_services s
         LEFT JOIN websites w ON s.id = w.node_id || ':http:' || w.name
         LEFT JOIN followed_services f ON f.service_id = s.id AND f.user_id = ?1
         WHERE w.owner_id IS NULL OR w.owner_id = ?1
         ORDER BY s.node_id, s.kind, s.name",
    )
    .bind(user.id)
    .fetch_all(&hub.db)
    .await?;
    let incidents = sqlx::query_as(
        "SELECT id, service_id, node_id, severity, title, details, started_at
         FROM incidents WHERE resolved_at IS NULL AND (service_id IS NULL
             OR service_id NOT IN (SELECT id FROM private_services WHERE owner_id <> ?))
         ORDER BY started_at DESC",
    )
    .bind(user.id)
    .fetch_all(&hub.db)
    .await?;

    let maintenance = db::setting(&hub.db, MAINTENANCE).await?;
    let users = users::list(&hub.db).await?;

    // Memory is authoritative for node status; the database can lag by 30 s.
    let owners = lock(&hub.owners).clone();
    let live = hub.live();
    for node in &mut nodes {
        node.status = "offline";
        if let Some(live) = live.get(&node.id) {
            node.status = live.status;
            node.latest = live
                .latest
                .as_ref()
                .map(|latest| latest.visible_to(&node.id, Some(user.id), &owners));
        }
    }
    drop(live);
    let recent_errors = lock(&hub.errors).iter().rev().cloned().collect();
    Ok(Json(Overview {
        nodes,
        services,
        incidents,
        recent_errors,
        maintenance,
        settings: lock(&hub.settings).clone().into(),
        user_id: user.id,
        users,
    }))
}

#[derive(Deserialize)]
struct MetricsQuery {
    range: Range,
}

#[derive(Clone, Copy, Deserialize)]
enum Range {
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
}

impl Range {
    /// (duration, step) in seconds: about 300 points per chart.
    fn window(self) -> (i64, i64) {
        match self {
            Self::Hour => (3600, 10),
            Self::Day => (86_400, 300),
            Self::Week => (7 * 86_400, 1800),
        }
    }
}

/// Averages over each interval starting at `ts`.
#[derive(Serialize, FromRow)]
struct MetricPoint {
    ts: i64,
    cpu_percent: f64,
    ram_used_bytes: i64,
    ram_total_bytes: i64,
    disk_used_bytes: i64,
    disk_total_bytes: i64,
    net_rx_bytes: i64,
    net_tx_bytes: i64,
}

async fn metrics(
    State(hub): State<Arc<Hub>>,
    Path(node): Path<String>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<Vec<MetricPoint>>, ApiError> {
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE id = ?")
        .bind(&node)
        .fetch_optional(&hub.db)
        .await?;
    if exists.is_none() {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "unknown server"));
    }
    let (duration, step) = query.range.window();
    let points = sqlx::query_as(
        "SELECT ts / ?1 * ?1 AS ts,
             avg(cpu_percent) AS cpu_percent,
             CAST(avg(ram_used_bytes) AS INTEGER) AS ram_used_bytes,
             max(ram_total_bytes) AS ram_total_bytes,
             CAST(avg(disk_used_bytes) AS INTEGER) AS disk_used_bytes,
             max(disk_total_bytes) AS disk_total_bytes,
             CAST(avg(net_rx_bytes) AS INTEGER) AS net_rx_bytes,
             CAST(avg(net_tx_bytes) AS INTEGER) AS net_tx_bytes
         FROM metrics_history WHERE node_id = ?2 AND ts >= ?3
         GROUP BY 1 ORDER BY 1",
    )
    .bind(step)
    .bind(&node)
    .bind(unix_now() - duration)
    .fetch_all(&hub.db)
    .await?;
    Ok(Json(points))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceUpdate {
    is_public: Option<bool>,
    /// Empty string: back to the original name.
    public_label: Option<String>,
    /// Only seen by the reader. Reserved for the websites added in the panel.
    is_private: Option<bool>,
    /// Shown on the status page of the reader.
    is_followed: Option<bool>,
}

async fn update_service(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Json(update): Json<ServiceUpdate>,
) -> Result<StatusCode, ApiError> {
    let invalid = |message| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message);
    let label = update.public_label.as_deref().map(str::trim);
    if label.is_some_and(|label| label.chars().count() > MAX_LABEL_CHARS) {
        return Err(invalid("label too long"));
    }
    visibility::check(&hub.db, user.id, &id).await?;

    let mut tx = hub.db.begin().await?;
    let owner = update.is_private.map(|private| private.then_some(user.id));
    if let Some(owner) = owner {
        let updated =
            sqlx::query("UPDATE websites SET owner_id = ? WHERE node_id || ':http:' || name = ?")
                .bind(owner)
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        if updated.rows_affected() == 0 && owner.is_some() {
            return Err(invalid("only a website added in the panel can be private"));
        }
    }
    let is_private: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM private_services WHERE id = ?)")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?;
    if is_private && update.is_public == Some(true) {
        return Err(invalid("a private website cannot be on the public page"));
    }
    sqlx::query(
        "UPDATE monitored_services SET is_public = coalesce(?1, is_public) AND NOT ?2,
             public_label = CASE WHEN ?3 IS NULL THEN public_label ELSE nullif(?3, '') END
         WHERE id = ?4",
    )
    .bind(update.is_public)
    .bind(is_private)
    .bind(label)
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    if let Some(followed) = update.is_followed {
        websites::follow(&mut tx, user.id, &id, followed).await?;
    }
    tx.commit().await?;
    if let Some(owner) = owner {
        hub.set_owner(id, owner);
    }
    Ok(StatusCode::NO_CONTENT)
}

pub fn unknown_service() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "unknown service")
}

#[derive(Deserialize)]
struct ActionRequest {
    action: AllowedAction,
}

async fn service_action(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Json(request): Json<ActionRequest>,
) -> Result<Json<Value>, ApiError> {
    visibility::check(&hub.db, user.id, &id).await?;
    let mut parts = id.splitn(3, ':');
    let (Some(node), Some(kind), Some(target)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(unknown_service());
    };
    let Some(target_kind) = ServiceKind::parse(kind) else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "no action available for this type of service",
        ));
    };

    let offline = || ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "agent offline");
    let commands = hub
        .live()
        .get(node)
        .map(|live| live.commands.clone())
        .ok_or_else(offline)?;
    let request_id = random_id().map_err(ApiError::internal)?;
    let (reply, result) = oneshot::channel();
    lock(&hub.pending).insert(
        request_id.clone(),
        PendingAction {
            node_id: node.to_owned(),
            reply,
        },
    );

    let command = HubCommand::ExecuteAction {
        request_id: request_id.clone(),
        target_kind,
        target_id: target.to_owned(),
        action: request.action,
    };
    let outcome = if commands.try_send(command).is_ok() {
        timeout(ACTION_TIMEOUT, result)
            .await
            .map_err(|_| ApiError::new(StatusCode::GATEWAY_TIMEOUT, "no response from the agent"))
            .and_then(|reply| reply.map_err(ApiError::internal))
    } else {
        Err(offline())
    };
    lock(&hub.pending).remove(&request_id);
    let (success, message) = outcome?;
    Ok(Json(json!({ "success": success, "message": message })))
}

/// Forgets a retired server, along with its history.
async fn delete_node(
    State(hub): State<Arc<Hub>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if hub.live().contains_key(&id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "server connected: stop its agent first",
        ));
    }
    let deleted = sqlx::query("DELETE FROM nodes WHERE id = ?")
        .bind(&id)
        .execute(&hub.db)
        .await?;
    match deleted.rows_affected() {
        0 => Err(ApiError::new(StatusCode::NOT_FOUND, "unknown server")),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[derive(Deserialize)]
struct MaintenanceRequest {
    /// Empty: end of the maintenance.
    message: String,
}

async fn set_maintenance(
    State(hub): State<Arc<Hub>>,
    Json(request): Json<MaintenanceRequest>,
) -> Result<StatusCode, ApiError> {
    let message = request.message.trim();
    if message.chars().count() > MAX_MAINTENANCE_CHARS {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "message too long",
        ));
    }
    db::set_setting(&hub.db, MAINTENANCE, message).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Apart from the overview: only sent when a server is being added.
async fn agent_token(State(hub): State<Arc<Hub>>) -> Json<Value> {
    Json(json!({ "token": hub.config.agent_token }))
}

async fn test_alert(State(hub): State<Arc<Hub>>) -> Result<StatusCode, ApiError> {
    let webhook = lock(&hub.settings).alerts.discord_webhook.clone();
    match hub.notifier.test(webhook.as_ref()).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e) => Err(ApiError::new(StatusCode::BAD_GATEWAY, format!("{e:#}"))),
    }
}

#[derive(Deserialize)]
struct TotpCode {
    code: String,
}

fn invalid_code() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid verification code",
    )
}

async fn totp_setup(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Json<Value>, ApiError> {
    let account = users::by_id(&hub.db, user.id).await?;
    if account.totp_key.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "2FA already enabled"));
    }
    let key = totp::generate_key().map_err(ApiError::internal)?;
    let secret = totp::base32(&key);
    let uri = totp::uri(&secret, &account.username);
    lock(&hub.totp_setup).insert(user.id, key);
    Ok(Json(json!({ "secret": secret, "uri": uri })))
}

async fn totp_enable(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Json(request): Json<TotpCode>,
) -> Result<StatusCode, ApiError> {
    let Some(key) = lock(&hub.totp_setup).get(&user.id).cloned() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "start the 2FA setup again",
        ));
    };
    if !hub.sessions.accept_code(user.id, &key, &request.code) {
        return Err(invalid_code());
    }
    users::set_totp_key(&hub.db, user.id, Some(&totp::hex(&key))).await?;
    lock(&hub.totp_setup).remove(&user.id);
    Ok(StatusCode::NO_CONTENT)
}

/// Requires a code: a stolen session is not enough to remove the protection.
async fn totp_disable(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Json(request): Json<TotpCode>,
) -> Result<StatusCode, ApiError> {
    if let Some(key) = users::by_id(&hub.db, user.id).await?.totp_key {
        let key = totp::from_hex(&key)?;
        if !hub.sessions.accept_code(user.id, &key, &request.code) {
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Err(invalid_code());
        }
        users::set_totp_key(&hub.db, user.id, None).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn events(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    ws: WebSocketUpgrade,
) -> Response {
    // Nothing is expected from the browser.
    ws.max_message_size(1024)
        .on_upgrade(move |socket| forward(socket, hub, user))
}

async fn forward(mut socket: WebSocket, hub: Arc<Hub>, user: CurrentUser) {
    let mut events = hub.events.subscribe();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                // Logged out, expired or deleted account.
                Ok(_) if hub.sessions.user(&user.session).is_none() => return,
                Ok(event) => {
                    let Some(json) = event.for_user(user.id) else { continue };
                    let sent =
                        timeout(SEND_TIMEOUT, socket.send(Message::Text(json.clone()))).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        return;
                    }
                }
                // Browser too slow: it resumes with the next events.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            message = socket.recv() => {
                if !matches!(message, Some(Ok(_))) {
                    return;
                }
            }
        }
    }
}
