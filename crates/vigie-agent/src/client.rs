use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use futures_util::{Sink, SinkExt, StreamExt};
use rustls::ClientConfig;
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        self, Bytes, Message,
        client::IntoClientRequest,
        http::{HeaderValue, Request, header::AUTHORIZATION},
    },
};
use tracing::{info, warn};
use url::Url;
use vigie_common::{
    config::{AgentConfig, HttpCheck, check_url, default_check_interval},
    protocol::{
        AgentMessage, AllowedAction, ErrorLog, HubCommand, ManagedService, ServiceKind,
        SystemMetrics, Website,
    },
};

use crate::probe::{self, Probes};

const NETWORK_TIMEOUT: Duration = Duration::from_secs(15);
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// Without incoming traffic for this long, the connection is considered dead.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

type Services = [watch::Receiver<Vec<ManagedService>>; 2];

/// Latest readings published by the collectors.
pub struct Sources {
    pub system: watch::Receiver<Option<SystemMetrics>>,
    pub services: Services,
    /// Declared in `agent.toml`.
    pub checks: Probes,
    /// Received from the hub. Kept while it is unreachable.
    pub websites: Option<(Vec<Website>, Probes)>,
    pub tls: Arc<ClientConfig>,
    pub errors: mpsc::Receiver<ErrorLog>,
}

struct Session<'a> {
    config: &'a AgentConfig,
    sources: Sources,
    // Outlives reconnections: the result of an action is not lost with the session.
    results_tx: mpsc::Sender<AgentMessage>,
    results_rx: mpsc::Receiver<AgentMessage>,
}

pub async fn run(config: &AgentConfig, sources: Sources) -> Result<()> {
    let request = build_request(config)?;
    let (results_tx, results_rx) = mpsc::channel(16);
    let mut session = Session {
        config,
        sources,
        results_tx,
        results_rx,
    };

    let mut backoff = MIN_BACKOFF;
    loop {
        let started = Instant::now();
        if let Err(e) = session.run(request.clone()).await {
            warn!("hub connection: {e:#}");
        }
        if started.elapsed() > MAX_BACKOFF {
            backoff = MIN_BACKOFF;
        }
        let delay = backoff + jitter(backoff);
        info!("retrying in {:.1} s", delay.as_secs_f32());
        tokio::time::sleep(delay).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn build_request(config: &AgentConfig) -> Result<Request<()>> {
    let mut request = config
        .agent
        .hub_url
        .as_str()
        .into_client_request()
        .context("hub_url")?;
    let mut value = HeaderValue::from_str(&format!("Bearer {}", config.agent.token))
        .context("token: forbidden characters")?;
    value.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, value);
    Ok(request)
}

/// Up to 25% jitter, so that the fleet does not come back all at once.
fn jitter(backoff: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    backoff.mul_f64(f64::from(nanos % 1000) / 4000.0)
}

impl Session<'_> {
    async fn run(&mut self, request: Request<()>) -> Result<()> {
        let (socket, _) = timeout(NETWORK_TIMEOUT, connect_async(request))
            .await
            .context("timed out")??;
        let (mut sink, mut stream) = socket.split();
        send(&mut sink, &register(self.config)).await?;
        info!("connected to the hub");

        let mut telemetry =
            tokio::time::interval(Duration::from_secs(self.config.agent.collect_interval_sec));
        telemetry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut ping = tokio::time::interval(PING_INTERVAL);
        let mut last_received = Instant::now();

        loop {
            tokio::select! {
                _ = telemetry.tick() => {
                    if let Some(message) = self.telemetry() {
                        send(&mut sink, &message).await?;
                    }
                }
                _ = ping.tick() => {
                    if last_received.elapsed() > SILENCE_LIMIT {
                        bail!("hub went silent");
                    }
                    send_raw(&mut sink, Message::Ping(Bytes::new())).await?;
                }
                Some(result) = self.results_rx.recv() => send(&mut sink, &result).await?,
                incoming = stream.next() => {
                    let message = incoming.context("connection closed")??;
                    last_received = Instant::now();
                    match message {
                        Message::Text(text) => match serde_json::from_str(&text) {
                            Ok(HubCommand::Ping) => {
                                send_raw(&mut sink, Message::Pong(Bytes::new())).await?;
                            }
                            Ok(HubCommand::ExecuteAction { request_id, target_kind, target_id, action }) => {
                                self.spawn_action(request_id, target_kind, target_id, action);
                            }
                            Ok(HubCommand::SetWebsites { websites }) => self.set_websites(websites),
                            Err(e) => warn!("command ignored: {e}"),
                        },
                        Message::Close(_) => bail!("connection closed by the hub"),
                        _ => {}
                    }
                }
            }
        }
    }

    fn telemetry(&mut self) -> Option<AgentMessage> {
        let sources = &mut self.sources;
        let system = sources.system.borrow().clone()?;
        let mut recent_errors = Vec::new();
        while let Ok(error) = sources.errors.try_recv() {
            recent_errors.push(error);
        }
        Some(AgentMessage::Telemetry {
            timestamp: unix_now(),
            system,
            services: sources
                .services
                .iter()
                .flat_map(|rx| rx.borrow().clone())
                .collect(),
            http_results: std::iter::once(&sources.checks)
                .chain(sources.websites.as_ref().map(|(_, probes)| probes))
                .flat_map(|probes| probes.results.borrow().clone())
                .flatten()
                .collect(),
            recent_errors,
        })
    }

    fn set_websites(&mut self, websites: Vec<Website>) {
        let sources = &mut self.sources;
        // Same list after a reconnection: the probes keep their results.
        if matches!(&sources.websites, Some((current, _)) if *current == websites) {
            return;
        }
        let declared = &self.config.http_checks;
        let checks = websites
            .iter()
            .filter(|site| !declared.iter().any(|check| check.name == site.name))
            .filter_map(|site| {
                let url = Url::parse(&site.url).ok()?;
                check_url(&url).ok()?;
                Some(HttpCheck {
                    name: site.name.clone(),
                    url,
                    expected_status: None,
                    interval_sec: default_check_interval(),
                })
            })
            .collect();
        info!("{} websites received from the hub", websites.len());
        let probes = probe::start(checks, &sources.tls, true);
        sources.websites = Some((websites, probes));
    }

    /// In its own task: a restart takes several seconds.
    fn spawn_action(
        &self,
        request_id: String,
        kind: ServiceKind,
        id: String,
        action: AllowedAction,
    ) {
        info!("action {action:?} requested on {kind:?} {id}");
        let services = self.sources.services.clone();
        let results = self.results_tx.clone();
        tokio::spawn(async move {
            let outcome = execute(&services, kind, &id, action).await;
            let message = AgentMessage::ActionResult {
                request_id,
                success: outcome.is_ok(),
                message: outcome.map_or_else(|e| format!("{e:#}"), |()| "ok".to_owned()),
            };
            // Only fails if the agent is shutting down.
            let _ = results.send(message).await;
        });
    }
}

async fn execute(
    services: &Services,
    kind: ServiceKind,
    id: &str,
    action: AllowedAction,
) -> Result<()> {
    // The target must have been discovered by the agent: the hub cannot aim at anything else.
    let known = services
        .iter()
        .any(|rx| rx.borrow().iter().any(|s| s.kind == kind && s.id == id));
    if !known {
        bail!("unknown service: {id}");
    }
    match kind {
        ServiceKind::Docker | ServiceKind::Pterodactyl => crate::docker::execute(id, action).await,
        ServiceKind::Pm2 => crate::pm2::execute(id, action).await,
    }
}

fn register(config: &AgentConfig) -> AgentMessage {
    use sysinfo::System;
    AgentMessage::Register {
        node_id: config.agent.server_name.clone(),
        hostname: System::host_name().unwrap_or_default(),
        os_info: System::long_os_version().unwrap_or_default(),
        agent_version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

async fn send<S>(sink: &mut S, message: &AgentMessage) -> Result<()>
where
    S: Sink<Message, Error = tungstenite::Error> + Unpin,
{
    send_raw(sink, Message::text(serde_json::to_string(message)?)).await
}

async fn send_raw<S>(sink: &mut S, message: Message) -> Result<()>
where
    S: Sink<Message, Error = tungstenite::Error> + Unpin,
{
    timeout(NETWORK_TIMEOUT, sink.send(message))
        .await
        .context("send: timed out")??;
    Ok(())
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
