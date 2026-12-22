//! Alert engine: watches server state, opens and closes incidents, notifies.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sqlx::{FromRow, SqlitePool};
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use url::Url;
use vigie_common::{
    config::AlertsConfig,
    http,
    protocol::{ManagedService, ServiceStatus},
};

use crate::{Event, Hub, Telemetry, lock, unix_now};

const TICK: Duration = Duration::from_secs(3);
/// After a hub restart, agents take up to 75 s to come back.
const RECONNECT_ALLOWANCE: i64 = 90;
/// Restart loop: at least `LOOP_RESTARTS` within `LOOP_WINDOW` seconds.
const LOOP_WINDOW: i64 = 300;
const LOOP_RESTARTS: u64 = 3;

const OFFLINE: &str = "Server unreachable";
const CPU: &str = "CPU overloaded";
const RAM: &str = "Memory almost full";
const DISK: &str = "Disk almost full";

pub async fn run(mut engine: Engine, hub: Arc<Hub>) {
    loop {
        tokio::time::sleep(TICK).await;
        if let Err(e) = engine.tick(&hub).await {
            error!("alert engine: {e}");
        }
    }
}

/// What an incident is about: (node, service identifier or title of the node alert).
type Key = (String, String);

struct Observation {
    key: Key,
    /// `None` for an alert about the whole node.
    service_id: Option<String>,
    subject: String,
    /// `None` if all is well.
    problem: Option<Problem>,
}

struct Problem {
    severity: &'static str,
    title: &'static str,
    details: String,
}

/// Debounce: a change only counts after lasting `grace` seconds.
struct Entry {
    since: i64,
    cleared_at: Option<i64>,
    /// Incident open in the database, with its title.
    incident: Option<(i64, String)>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Forget,
    Open,
    Resolve { at: i64 },
}

impl Entry {
    fn step(&mut self, failing: bool, now: i64, grace: i64) -> Step {
        match (failing, &self.incident) {
            (true, None) if now - self.since >= grace => Step::Open,
            (true, _) => {
                self.cleared_at = None;
                Step::Wait
            }
            (false, None) => Step::Forget,
            (false, Some(_)) => {
                let at = *self.cleared_at.get_or_insert(now);
                if now - at >= grace {
                    Step::Resolve { at }
                } else {
                    Step::Wait
                }
            }
        }
    }
}

#[derive(FromRow)]
struct OpenIncident {
    id: i64,
    service_id: Option<String>,
    node_id: String,
    title: String,
    started_at: i64,
}

#[derive(FromRow)]
struct ServiceRow {
    id: String,
    node_id: String,
    name: String,
    status: String,
    is_public: bool,
}

pub struct Engine {
    entries: HashMap<Key, Entry>,
    /// Restart readings (date, counter), by service.
    restarts: HashMap<String, VecDeque<(i64, u64)>>,
    /// Services seen running: a container that died long ago does not alert.
    seen_running: HashSet<String>,
    seen_nodes: HashSet<String>,
    started_at: i64,
}

impl Engine {
    /// Picks up the incidents left open by the previous run.
    pub async fn load(db: &SqlitePool) -> sqlx::Result<Self> {
        let open: Vec<OpenIncident> = sqlx::query_as(
            "SELECT id, service_id, node_id, title, started_at FROM incidents
             WHERE resolved_at IS NULL AND node_id IS NOT NULL",
        )
        .fetch_all(db)
        .await?;
        let mut seen_running = HashSet::new();
        let entries = open
            .into_iter()
            .map(|incident| {
                seen_running.extend(incident.service_id.clone());
                let target = incident
                    .service_id
                    .unwrap_or_else(|| incident.title.clone());
                let entry = Entry {
                    since: incident.started_at,
                    cleared_at: None,
                    incident: Some((incident.id, incident.title)),
                };
                ((incident.node_id, target), entry)
            })
            .collect();
        Ok(Self {
            entries,
            restarts: HashMap::new(),
            seen_running,
            seen_nodes: HashSet::new(),
            started_at: unix_now(),
        })
    }

    async fn tick(&mut self, hub: &Hub) -> sqlx::Result<()> {
        let now = unix_now();
        let nodes: Vec<String> = sqlx::query_scalar("SELECT id FROM nodes")
            .fetch_all(&hub.db)
            .await?;
        let services: Vec<ServiceRow> = sqlx::query_as(
            "SELECT id, node_id, coalesce(public_label, name) AS name, status, is_public
                 FROM monitored_services",
        )
        .fetch_all(&hub.db)
        .await?;
        let live: HashMap<String, Option<Telemetry>> = hub
            .live()
            .iter()
            .map(|(id, node)| (id.clone(), node.latest.clone()))
            .collect();

        let config = lock(&hub.settings).alerts.clone();
        let mut observations = Vec::new();
        for node in &nodes {
            let rows = services.iter().filter(|row| row.node_id == *node);
            self.observe(node, live.get(node), rows, &config, now, &mut observations);
        }
        // Deleted servers and purged services, incidents included.
        let service_ids: HashSet<&str> = services.iter().map(|row| row.id.as_str()).collect();
        self.entries.retain(|(node, target), _| {
            nodes.contains(node) && (!target.contains(':') || service_ids.contains(target.as_str()))
        });
        self.restarts
            .retain(|id, _| service_ids.contains(id.as_str()));
        self.seen_running
            .retain(|id| service_ids.contains(id.as_str()));

        for observation in observations {
            self.apply(hub, observation, now, &config).await?;
        }
        Ok(())
    }

    /// `live`: `None` if the node is disconnected, `Some(None)` before its first reading.
    fn observe<'a>(
        &mut self,
        node: &str,
        live: Option<&Option<Telemetry>>,
        rows: impl Iterator<Item = &'a ServiceRow>,
        config: &AlertsConfig,
        now: i64,
        out: &mut Vec<Observation>,
    ) {
        if live.is_some() {
            self.seen_nodes.insert(node.to_owned());
        }
        if live.is_some()
            || self.seen_nodes.contains(node)
            || now - self.started_at > RECONNECT_ALLOWANCE
        {
            let problem = live.is_none().then(|| Problem {
                severity: "critical",
                title: OFFLINE,
                details: "The agent is no longer connected to the hub.".to_owned(),
            });
            out.push(node_observation(node, OFFLINE, problem));
        }
        // Unreachable node: the state of its services is unknown, their incidents are frozen.
        let Some(Some(telemetry)) = live else {
            return;
        };
        observe_resources(node, telemetry, config, out);

        let mut problems: HashMap<String, Option<Problem>> = HashMap::new();
        for service in &telemetry.services {
            let id = format!("{node}:{}:{}", service.kind.as_str(), service.id);
            let problem = self.service_problem(&id, service, now);
            problems.insert(id, problem);
        }
        for check in &telemetry.http_results {
            let problem = (!check.ok).then(|| Problem {
                severity: "critical",
                title: "Unavailable",
                details: check.error.clone().unwrap_or_default(),
            });
            problems.insert(format!("{node}:http:{}", check.name), problem);
        }
        for row in rows {
            let problem = problems.remove(&row.id).flatten().or_else(|| {
                // A deliberate stop only alerts if it is visible on the public page.
                (row.is_public && row.status == "stopped").then(|| Problem {
                    severity: "critical",
                    title: "Service stopped",
                    details: String::new(),
                })
            });
            out.push(Observation {
                key: (node.to_owned(), row.id.clone()),
                service_id: Some(row.id.clone()),
                subject: format!("{} ({node})", row.name),
                problem,
            });
        }
    }

    fn service_problem(&mut self, id: &str, service: &ManagedService, now: i64) -> Option<Problem> {
        let history = self.restarts.entry(id.to_owned()).or_default();
        // Counter reset: the container was recreated.
        if history
            .back()
            .is_some_and(|(_, count)| *count > service.restarts)
        {
            history.clear();
        }
        // Only record changes; the first reading is the reference.
        if history
            .back()
            .is_none_or(|(_, count)| *count != service.restarts)
        {
            history.push_back((now, service.restarts));
        }
        // Keep the last reading before the window: it is the value at its start.
        while history.get(1).is_some_and(|(at, _)| now - at > LOOP_WINDOW) {
            history.pop_front();
        }
        let restarts = history
            .front()
            .map_or(0, |(_, first)| service.restarts - first);

        if service.status == ServiceStatus::Running {
            self.seen_running.insert(id.to_owned());
        }
        let (title, details) = if restarts >= LOOP_RESTARTS {
            ("Restart loop", format!("{restarts} restarts in 5 minutes."))
        } else if service.status != ServiceStatus::Errored || !self.seen_running.contains(id) {
            return None;
        } else if service.oom_killed {
            (
                "Killed: out of memory",
                "Memory limit exceeded (OOMKilled).".to_owned(),
            )
        } else {
            (
                "Unexpected exit",
                "The process exited with an error.".to_owned(),
            )
        };
        Some(Problem {
            severity: "critical",
            title,
            details,
        })
    }

    async fn apply(
        &mut self,
        hub: &Hub,
        observation: Observation,
        now: i64,
        config: &AlertsConfig,
    ) -> sqlx::Result<()> {
        let grace = i64::from(config.grace_sec);
        let Observation {
            key,
            service_id,
            subject,
            problem,
        } = observation;
        // The Discord channel is shared: a private website is never mentioned there.
        let owner = service_id.as_deref().and_then(|id| hub.owner(id));
        let webhook = config.discord_webhook.as_ref().filter(|_| owner.is_none());
        if problem.is_none() && !self.entries.contains_key(&key) {
            return Ok(());
        }
        let entry = self.entries.entry(key.clone()).or_insert(Entry {
            since: now,
            cleared_at: None,
            incident: None,
        });
        // The entry is only changed after the database write: a failure will be retried.
        match (entry.step(problem.is_some(), now, grace), problem) {
            (Step::Open, Some(problem)) => {
                let id = sqlx::query(
                    "INSERT INTO incidents (service_id, node_id, severity, title, details, started_at)
                     VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&service_id)
                .bind(&key.0)
                .bind(problem.severity)
                .bind(problem.title)
                .bind(&problem.details)
                .bind(entry.since)
                .execute(&hub.db)
                .await?
                .last_insert_rowid();
                entry.incident = Some((id, problem.title.to_owned()));
                warn!("incident: {subject}: {}", problem.title);
                hub.publish(
                    &Event::Incident {
                        node_id: &key.0,
                        title: problem.title,
                        resolved: false,
                    },
                    owner,
                );
                hub.notifier.send(
                    webhook,
                    Notification {
                        title: format!("{subject}: {}", problem.title),
                        text: problem.details,
                        color: if problem.severity == "critical" {
                            RED
                        } else {
                            ORANGE
                        },
                        at: entry.since,
                    },
                );
            }
            (Step::Resolve { at }, _) => {
                if let Some((id, title)) = &entry.incident {
                    sqlx::query("UPDATE incidents SET resolved_at = ? WHERE id = ?")
                        .bind(at)
                        .bind(id)
                        .execute(&hub.db)
                        .await?;
                    info!("recovered: {subject}: {title}");
                    hub.publish(
                        &Event::Incident {
                            node_id: &key.0,
                            title,
                            resolved: true,
                        },
                        owner,
                    );
                    hub.notifier.send(
                        webhook,
                        Notification {
                            title: format!("{subject}: recovered"),
                            text: format!("{title}, lasted {}.", duration(at - entry.since)),
                            color: GREEN,
                            at,
                        },
                    );
                }
                self.entries.remove(&key);
            }
            (Step::Forget, _) => {
                self.entries.remove(&key);
            }
            _ => {}
        }
        Ok(())
    }
}

fn node_observation(node: &str, title: &str, problem: Option<Problem>) -> Observation {
    Observation {
        key: (node.to_owned(), title.to_owned()),
        service_id: None,
        subject: node.to_owned(),
        problem,
    }
}

fn observe_resources(
    node: &str,
    telemetry: &Telemetry,
    config: &AlertsConfig,
    out: &mut Vec<Observation>,
) {
    let system = &telemetry.system;
    let fullest = system
        .disks
        .iter()
        .map(|disk| (percent(disk.used, disk.total), disk.mount.as_str()))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((0.0, ""));
    for (title, value, limit, place) in [
        (CPU, f64::from(system.cpu_percent), config.cpu_percent, ""),
        (
            RAM,
            percent(system.ram_used, system.ram_total),
            config.ram_percent,
            "",
        ),
        (DISK, fullest.0, config.disk_percent, fullest.1),
    ] {
        let problem = (value >= limit).then(|| Problem {
            severity: "warning",
            title,
            details: format!("{place} {value:.0}% used, threshold at {limit:.0}%.")
                .trim()
                .to_owned(),
        });
        out.push(node_observation(node, title, problem));
    }
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 / total as f64 * 100.0
    }
}

fn duration(seconds: i64) -> String {
    match seconds {
        ..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{} h {:02}", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{} d {} h", seconds / 86_400, seconds % 86_400 / 3600),
    }
}

const RED: u32 = 0xdc_3c_3d;
const ORANGE: u32 = 0xfb_b3_15;
const GREEN: u32 = 0x0a_ac_23;
const RETRY_DELAYS: [u64; 3] = [5, 30, 120];

struct Notification {
    title: String,
    text: String,
    color: u32,
    at: i64,
}

/// Delivery to Discord, in its own task. The webhook can change at any time.
pub struct Notifier {
    queue: mpsc::Sender<(Url, Notification)>,
    tls: Arc<rustls::ClientConfig>,
}

impl Notifier {
    pub fn start() -> Result<Self> {
        let tls = http::tls_config()?;
        let (queue, mut pending) = mpsc::channel::<(Url, Notification)>(100);
        let sender = tls.clone();
        tokio::spawn(async move {
            while let Some((webhook, notification)) = pending.recv().await {
                deliver(&webhook, &sender, &notification).await;
            }
        });
        Ok(Self { queue, tls })
    }

    /// Without a webhook, incidents are only recorded.
    fn send(&self, webhook: Option<&Url>, notification: Notification) {
        if let Some(webhook) = webhook
            && self
                .queue
                .try_send((webhook.clone(), notification))
                .is_err()
        {
            error!("notification dropped: queue full");
        }
    }

    pub async fn test(&self, webhook: Option<&Url>) -> Result<()> {
        let webhook = webhook.context("no Discord webhook configured")?;
        let notification = Notification {
            title: "Vigie: test message".to_owned(),
            text: "Alerts will arrive in this channel.".to_owned(),
            color: GREEN,
            at: unix_now(),
        };
        post(webhook, &self.tls, &notification).await
    }
}

async fn deliver(webhook: &Url, tls: &Arc<rustls::ClientConfig>, notification: &Notification) {
    for delay in RETRY_DELAYS.map(Some).into_iter().chain([None]) {
        // The URL is a secret: it never appears in any message.
        let Err(e) = post(webhook, tls, notification).await else {
            return;
        };
        if let Some(delay) = delay {
            warn!("Discord: {e:#}, retrying in {delay} s");
            tokio::time::sleep(Duration::from_secs(delay)).await;
        } else {
            error!("Discord: {e:#}, notification dropped");
        }
    }
}

async fn post(
    webhook: &Url,
    tls: &Arc<rustls::ClientConfig>,
    notification: &Notification,
) -> Result<()> {
    let status = http::post_json(webhook, tls, &payload(notification).to_string()).await?;
    ensure!((200..300).contains(&status), "status {status}");
    Ok(())
}

fn payload(notification: &Notification) -> Value {
    // Discord limits: 256 and 4096 characters.
    let clip = |text: &str, max| text.chars().take(max).collect::<String>();
    json!({
        "username": "Vigie",
        "allowed_mentions": { "parse": [] },
        "embeds": [{
            "title": clip(&notification.title, 256),
            "description": format!("{}\n<t:{}:R>", clip(&notification.text, 2000), notification.at),
            "color": notification.color,
        }],
    })
}

#[cfg(test)]
mod tests {
    use vigie_common::protocol::ServiceKind;

    use super::*;

    #[test]
    fn debounce() {
        let mut entry = Entry {
            since: 100,
            cleared_at: None,
            incident: None,
        };
        assert_eq!(entry.step(true, 159, 60), Step::Wait);
        assert_eq!(entry.step(false, 159, 60), Step::Forget);
        assert_eq!(entry.step(true, 160, 60), Step::Open);
        entry.incident = Some((1, String::new()));
        assert_eq!(entry.step(true, 500, 60), Step::Wait);
        assert_eq!(entry.step(false, 600, 60), Step::Wait);
        assert_eq!(entry.step(true, 630, 60), Step::Wait, "relapse");
        assert_eq!(entry.step(false, 700, 60), Step::Wait);
        assert_eq!(entry.step(false, 760, 60), Step::Resolve { at: 700 });
    }

    #[test]
    fn service_failures() {
        let mut engine = Engine {
            entries: HashMap::new(),
            restarts: HashMap::new(),
            seen_running: HashSet::new(),
            seen_nodes: HashSet::new(),
            started_at: 0,
        };
        let mut check = |now, status, restarts, oom_killed| {
            let service = ManagedService {
                kind: ServiceKind::Pm2,
                id: "u/a".into(),
                name: "a".into(),
                status,
                cpu: 0.0,
                ram: 0,
                ram_limit: None,
                restarts,
                uptime_sec: None,
                oom_killed,
            };
            engine
                .service_problem("n:pm2:u/a", &service, now)
                .map(|p| p.title)
        };
        use ServiceStatus::{Errored, Running, Stopped};
        assert_eq!(
            check(0, Errored, 50, false),
            None,
            "dead before monitoring started"
        );
        assert_eq!(check(1, Running, 50, false), None);
        assert_eq!(check(2, Errored, 50, false), Some("Unexpected exit"));
        assert_eq!(check(3, Errored, 50, true), Some("Killed: out of memory"));
        assert_eq!(check(4, Stopped, 50, false), None, "deliberate stop");
        assert_eq!(check(10, Running, 52, false), None);
        assert_eq!(check(20, Running, 53, false), Some("Restart loop"));
        assert_eq!(check(200, Running, 53, false), Some("Restart loop"));
        assert_eq!(check(400, Running, 53, false), None, "window elapsed");
        assert_eq!(check(500, Running, 0, false), None, "container recreated");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(3600 * 5 + 120), "5 h 02");
        assert_eq!(duration(86_400 * 2 + 3600), "2 d 1 h");
    }
}
