//! Agent connections: `/ws/agent`.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use axum::{
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
};
use subtle::ConstantTimeEq;
use tokio::{sync::mpsc, time::timeout};
use tracing::{error, info, warn};
use vigie_common::{
    config::is_valid_node_id,
    protocol::{AgentMessage, ErrorLog, HubCommand, ServiceStatus, Website},
};

use crate::{
    Event, Hub, LiveNode, MAX_RECENT_ERRORS, NodeError, Telemetry,
    db::{self, ServiceRow},
    lock, unix_now, websites,
};

const MAX_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const REGISTER_TIMEOUT: Duration = Duration::from_secs(15);
/// The agent sends a ping every 20 s, whatever its collection rate.
const SILENCE_LIMIT: Duration = Duration::from_mins(1);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
const NODE_REFRESH: Duration = Duration::from_secs(30);
/// Beyond this, a service missing from the readings is considered stopped.
const SERVICE_GRACE: Duration = Duration::from_secs(30);

pub async fn upgrade(
    State(hub): State<Arc<Hub>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
        .unwrap_or_default();
    if !bool::from(token.ct_eq(hub.config.agent_token.as_bytes())) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.max_message_size(MAX_MESSAGE_SIZE)
        .on_upgrade(move |socket| async move {
            if let Err(e) = handle(&hub, socket).await {
                warn!("agent rejected: {e:#}");
            }
        })
}

async fn handle(hub: &Hub, mut socket: WebSocket) -> Result<()> {
    let first = timeout(REGISTER_TIMEOUT, receive(&mut socket))
        .await
        .context("timed out")??;
    let AgentMessage::Register {
        node_id,
        hostname,
        os_info,
        agent_version,
    } = first
    else {
        bail!("expected a registration");
    };
    ensure!(is_valid_node_id(&node_id), "invalid node_id");
    db::upsert_node(&hub.db, &node_id, &hostname, &os_info).await?;

    let connection = hub.connection_id();
    let (commands, mut commands_rx) = mpsc::channel(16);
    let live = LiveNode {
        connection,
        agent_version: agent_version.clone(),
        commands,
        status: "online",
        latest: None,
    };
    // Replacing the entry closes the channel of the old connection, which stops.
    if hub.live().insert(node_id.clone(), live).is_some() {
        warn!("{node_id}: connection replaced (duplicate server_name?)");
    }
    info!("{node_id} connected (agent {agent_version})");
    hub.publish(
        &Event::NodeStatus {
            node_id: &node_id,
            status: "online",
        },
        None,
    );

    let mut session = Session::new(hub, &node_id, connection).await?;
    // Read after the node went live: a website added in the meantime arrives as a command.
    let websites = websites::list(&hub.db, &node_id).await?;
    session.websites = names(&websites);
    let command = HubCommand::SetWebsites { websites };
    timeout(
        SEND_TIMEOUT,
        socket.send(Message::text(serde_json::to_string(&command)?)),
    )
    .await
    .context("send: timed out")??;

    let reason = loop {
        tokio::select! {
            command = commands_rx.recv() => {
                let Some(command) = command else { break "replaced".to_owned() };
                if let HubCommand::SetWebsites { websites } = &command {
                    session.set_websites(names(websites));
                }
                let json = serde_json::to_string(&command)?;
                match timeout(SEND_TIMEOUT, socket.send(Message::text(json))).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => break e.to_string(),
                    Err(_) => break "send: timed out".to_owned(),
                }
            }
            message = receive(&mut socket) => match message {
                Ok(message) => session.process(message).await,
                Err(e) => break format!("{e:#}"),
            },
        }
    };
    info!("{node_id} disconnected: {reason}");
    session.close().await;
    Ok(())
}

/// Next application message. Cancel-safe: every wait is a plain `recv`.
async fn receive(socket: &mut WebSocket) -> Result<AgentMessage> {
    loop {
        let message = timeout(SILENCE_LIMIT, socket.recv())
            .await
            .context("agent went silent")?
            .context("connection closed")??;
        match message {
            Message::Text(text) => match serde_json::from_str(&text) {
                Ok(message) => return Ok(message),
                // Agent of another version: ignore rather than disconnect.
                Err(e) => warn!("agent message ignored: {e}"),
            },
            Message::Close(_) => bail!("closed by the agent"),
            _ => {}
        }
    }
}

struct Session<'a> {
    hub: &'a Hub,
    node: &'a str,
    connection: u64,
    /// Last status written to the database and last appearance, to write only changes.
    known: HashMap<String, (ServiceRow, Instant)>,
    /// Names of the websites added in the panel.
    websites: HashSet<String>,
    status: &'static str,
    node_written_at: Instant,
}

impl<'a> Session<'a> {
    async fn new(hub: &'a Hub, node: &'a str, connection: u64) -> Result<Self> {
        let now = Instant::now();
        let rows = db::node_services(&hub.db, node).await?;
        Ok(Self {
            hub,
            node,
            connection,
            known: rows
                .into_iter()
                .map(|row| (row.id.clone(), (row, now)))
                .collect(),
            websites: HashSet::new(),
            status: "online",
            node_written_at: now,
        })
    }

    /// Forgets what is known about added and removed websites: the former must be written
    /// again, the latter must not come back as stopped.
    fn set_websites(&mut self, websites: HashSet<String>) {
        for name in self.websites.symmetric_difference(&websites) {
            self.known.remove(&format!("{}:http:{name}", self.node));
        }
        self.websites = websites;
    }

    async fn process(&mut self, message: AgentMessage) {
        match message {
            AgentMessage::Telemetry {
                system,
                services,
                mut http_results,
                recent_errors,
                ..
            } => {
                // Reading sent before the agent learned that a website was removed.
                http_results.retain(|check| !check.managed || self.websites.contains(&check.name));
                let telemetry = Telemetry {
                    timestamp: unix_now(),
                    system,
                    services,
                    http_results,
                };
                self.telemetry(telemetry, recent_errors).await;
            }
            AgentMessage::ActionResult {
                request_id,
                success,
                message,
            } => {
                let mut pending = lock(&self.hub.pending);
                if pending
                    .get(&request_id)
                    .is_some_and(|action| action.node_id == self.node)
                    && let Some(action) = pending.remove(&request_id)
                {
                    // Fails if the browser is no longer waiting.
                    let _ = action.reply.send((success, message));
                }
            }
            AgentMessage::Register { .. } => warn!("{}: repeated registration", self.node),
        }
    }

    async fn telemetry(&mut self, telemetry: Telemetry, errors: Vec<ErrorLog>) {
        // A private website must not degrade the server for everyone else.
        let status = {
            let owners = lock(&self.hub.owners);
            node_status(&telemetry.visible_to(self.node, None, &owners))
        };
        // An unavailable database must not interrupt live updates.
        if let Err(e) = self.persist(&telemetry, status).await {
            error!("{}: database write: {e}", self.node);
        }
        self.hub.publish(
            &Event::Telemetry {
                node_id: self.node,
                status,
                telemetry: &telemetry,
                recent_errors: &errors,
            },
            None,
        );

        if !errors.is_empty() {
            let mut recent = lock(&self.hub.errors);
            recent.extend(errors.into_iter().map(|error| NodeError {
                node_id: self.node.to_owned(),
                error,
            }));
            let excess = recent.len().saturating_sub(MAX_RECENT_ERRORS);
            recent.drain(..excess);
        }
        if let Some(live) = self.hub.live().get_mut(self.node)
            && live.connection == self.connection
        {
            live.status = status;
            live.latest = Some(telemetry);
        }
    }

    async fn persist(&mut self, telemetry: &Telemetry, status: &'static str) -> sqlx::Result<()> {
        let now = Instant::now();
        let mut changed = Vec::new();
        let mut gone = Vec::new();
        for row in db::service_rows(self.node, telemetry) {
            match self.known.get_mut(&row.id) {
                Some((known, seen)) if *known == row => *seen = now,
                _ => changed.push(row),
            }
        }
        for (row, seen) in self.known.values() {
            if now.duration_since(*seen) <= SERVICE_GRACE {
                continue;
            }
            // Never named by the panel: what remains of a deleted game server.
            if row.kind == "pterodactyl" && row.id.ends_with(&format!(":{}", row.name)) {
                gone.push(row.id.clone());
            }
            if row.status != "stopped" && !changed.iter().any(|c| c.id == row.id) {
                changed.push(ServiceRow {
                    status: "stopped".to_owned(),
                    ..row.clone()
                });
            }
        }
        let refresh_node =
            status != self.status || now.duration_since(self.node_written_at) > NODE_REFRESH;

        let mut tx = self.hub.db.begin().await?;
        db::insert_metrics(&mut tx, self.node, telemetry).await?;
        for row in &changed {
            db::upsert_service(&mut tx, self.node, row).await?;
        }
        for id in &gone {
            db::delete_unconfigured(&mut tx, id).await?;
        }
        if refresh_node {
            db::set_node_status(&mut tx, self.node, status).await?;
        }
        tx.commit().await?;

        // Only after the commit: a failed write will be retried on the next reading.
        self.known
            .extend(changed.into_iter().map(|row| (row.id.clone(), (row, now))));
        for id in &gone {
            self.known.remove(id);
        }
        if refresh_node {
            self.status = status;
            self.node_written_at = now;
        }
        Ok(())
    }

    async fn close(self) {
        {
            let mut live = self.hub.live();
            // Already replaced by a more recent connection: the node stays online.
            if live
                .get(self.node)
                .is_none_or(|node| node.connection != self.connection)
            {
                return;
            }
            live.remove(self.node);
        }
        self.hub.publish(
            &Event::NodeStatus {
                node_id: self.node,
                status: "offline",
            },
            None,
        );
        let written = async {
            let mut db = self.hub.db.acquire().await?;
            db::set_node_status(&mut db, self.node, "offline").await
        };
        if let Err(e) = written.await {
            error!("{}: database write: {e}", self.node);
        }
    }
}

fn names(websites: &[Website]) -> HashSet<String> {
    websites.iter().map(|site| site.name.clone()).collect()
}

fn node_status(telemetry: &Telemetry) -> &'static str {
    let failing = telemetry
        .services
        .iter()
        .any(|s| s.status == ServiceStatus::Errored)
        || telemetry.http_results.iter().any(|check| !check.ok);
    if failing { "degraded" } else { "online" }
}
