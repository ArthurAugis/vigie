//! Agent <-> hub WebSocket contract. Timestamps in Unix seconds, sizes in bytes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentMessage {
    Register {
        /// Equal to `server_name`: stable, chosen by the administrator.
        node_id: String,
        hostname: String,
        os_info: String,
        agent_version: String,
    },
    Telemetry {
        timestamp: i64,
        system: SystemMetrics,
        services: Vec<ManagedService>,
        http_results: Vec<HttpResult>,
        recent_errors: Vec<ErrorLog>,
    },
    ActionResult {
        request_id: String,
        success: bool,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubCommand {
    Ping,
    ExecuteAction {
        request_id: String,
        target_kind: ServiceKind,
        target_id: String,
        action: AllowedAction,
    },
    /// Complete list, sent on every connection and after every change. Since 0.2.0.
    SetWebsites {
        websites: Vec<Website>,
    },
}

/// Website added in the administration panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Website {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemMetrics {
    pub cpu_percent: f32,
    pub cpu_per_core: Vec<f32>,
    /// Averages over 1, 5 and 15 minutes.
    pub load_avg: [f64; 3],
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub disks: Vec<DiskUsage>,
    /// Rates in bytes per second.
    pub net_rx: u64,
    pub net_tx: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskUsage {
    pub mount: String,
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    Docker,
    Pterodactyl,
    Pm2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Running,
    Stopped,
    Errored,
}

impl ServiceKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Pterodactyl => "pterodactyl",
            Self::Pm2 => "pm2",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        [Self::Docker, Self::Pterodactyl, Self::Pm2]
            .into_iter()
            .find(|kind| kind.as_str() == raw)
    }
}

impl ServiceStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Errored => "errored",
        }
    }
}

/// Whitelist: the only operations the hub can request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowedAction {
    Restart,
    Stop,
    Start,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedService {
    pub kind: ServiceKind,
    /// Stable identifier. Docker: container name (the ID changes on every recreation).
    /// PM2: `user/application`.
    pub id: String,
    pub name: String,
    pub status: ServiceStatus,
    /// 100 = one saturated core.
    pub cpu: f32,
    pub ram: u64,
    /// `None` if no limit is set.
    pub ram_limit: Option<u64>,
    pub restarts: u64,
    /// PM2 only, running application.
    pub uptime_sec: Option<u64>,
    pub oom_killed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpResult {
    pub name: String,
    pub url: String,
    /// `None` for a TCP probe or if the server did not answer.
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    /// Negative if the certificate has expired.
    pub ssl_days_left: Option<i64>,
    pub ok: bool,
    pub error: Option<String>,
    /// Comes from the hub, not from `agent.toml`.
    #[serde(default)]
    pub managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorLog {
    pub source: ServiceKind,
    pub service_name: String,
    pub message: String,
    pub timestamp: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format() {
        let command: HubCommand = serde_json::from_str(
            r#"{"type":"execute_action","request_id":"r1","target_kind":"pm2","target_id":"api","action":"restart"}"#,
        )
        .unwrap();
        assert!(matches!(
            command,
            HubCommand::ExecuteAction {
                target_kind: ServiceKind::Pm2,
                action: AllowedAction::Restart,
                ..
            }
        ));
        assert_eq!(
            serde_json::to_string(&HubCommand::Ping).unwrap(),
            r#"{"type":"ping"}"#
        );
    }

    #[test]
    fn action_outside_whitelist_is_rejected() {
        let json = r#"{"type":"execute_action","request_id":"r1","target_kind":"docker","target_id":"x","action":"exec"}"#;
        assert!(serde_json::from_str::<HubCommand>(json).is_err());
    }
}
