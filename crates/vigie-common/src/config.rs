use std::{
    collections::HashSet,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

// No `Debug`: the token must never end up in a log.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub agent: AgentSection,
    #[serde(default)]
    pub autodiscover: Autodiscover,
    #[serde(default)]
    pub http_checks: Vec<HttpCheck>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSection {
    pub server_name: String,
    pub hub_url: String,
    pub token: String,
    #[serde(default = "default_collect_interval")]
    pub collect_interval_sec: u64,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Autodiscover {
    pub docker: bool,
    pub pm2: bool,
    pub pterodactyl: bool,
}

impl Default for Autodiscover {
    fn default() -> Self {
        Self {
            docker: true,
            pm2: true,
            pterodactyl: true,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpCheck {
    pub name: String,
    /// `http://`, `https://` or `tcp://host:port`.
    pub url: Url,
    /// Redirects are not followed: expect 301 if the site redirects.
    /// `None`, for websites added on the hub: anything but an error.
    #[serde(default = "default_expected_status")]
    pub expected_status: Option<u16>,
    #[serde(default = "default_check_interval")]
    pub interval_sec: u64,
}

fn default_collect_interval() -> u64 {
    2
}

fn default_expected_status() -> Option<u16> {
    Some(200)
}

#[must_use]
pub fn default_check_interval() -> u64 {
    30
}

fn load<T>(path: &Path, parse: impl Fn(&str) -> Result<T>) -> Result<T> {
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&raw).with_context(|| format!("invalid configuration: {}", path.display()))
}

fn from_toml<T: DeserializeOwned>(raw: &str) -> Result<T> {
    // `message()` only: the full output quotes the faulty line, hence sometimes a secret.
    toml::from_str(raw).map_err(|e| {
        let line = e
            .span()
            .map_or(0, |s| raw[..s.start].matches('\n').count() + 1);
        anyhow::anyhow!("line {line}: {}", e.message())
    })
}

/// `:` separates the fields of service identifiers on the hub.
#[must_use]
pub fn is_valid_node_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HubFile {
    hub: HubConfig,
    #[serde(default)]
    alerts: AlertsConfig,
}

// No `Debug`: contains the agents' token.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubConfig {
    /// Behind a reverse proxy that terminates TLS.
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    #[serde(default = "default_database")]
    pub database: PathBuf,
    /// Key shared by all agents.
    pub agent_token: String,
    /// First account, created with the database. Accounts are then managed in the panel.
    pub admin_user: String,
    /// Produced by `vigie hash-password`.
    pub admin_password_hash: String,
    #[serde(default = "default_retention")]
    pub retention_days: u32,
    /// Read from its own `[alerts]` table.
    #[serde(skip)]
    pub alerts: AlertsConfig,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AlertsConfig {
    /// Secret: anyone who knows it can post to the channel.
    pub discord_webhook: Option<Url>,
    /// How long a problem, or its recovery, must last before it counts.
    pub grace_sec: u32,
    /// Thresholds in percent.
    pub cpu_percent: f64,
    pub ram_percent: f64,
    pub disk_percent: f64,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            discord_webhook: None,
            grace_sec: 60,
            cpu_percent: 90.0,
            ram_percent: 90.0,
            disk_percent: 90.0,
        }
    }
}

impl AlertsConfig {
    pub fn validate(&self) -> Result<()> {
        if let Some(webhook) = &self.discord_webhook {
            ensure!(
                webhook.scheme() == "https" || webhook.host_str() == Some("127.0.0.1"),
                "discord_webhook must use https://"
            );
        }
        for (name, percent) in [
            ("cpu_percent", self.cpu_percent),
            ("ram_percent", self.ram_percent),
            ("disk_percent", self.disk_percent),
        ] {
            ensure!(
                (1.0..=100.0).contains(&percent),
                "{name} must be between 1 and 100"
            );
        }
        Ok(())
    }
}

pub fn check_retention(days: u32) -> Result<()> {
    ensure!(
        (1..=365).contains(&days),
        "retention_days must be between 1 and 365"
    );
    Ok(())
}

fn default_listen() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8080))
}

fn default_database() -> PathBuf {
    "/var/lib/vigie/vigie.db".into()
}

fn default_retention() -> u32 {
    7
}

impl HubConfig {
    pub fn load(path: &Path) -> Result<Self> {
        load(path, Self::parse)
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let HubFile { hub, alerts } = from_toml(raw)?;
        let config = Self { alerts, ..hub };
        config.alerts.validate()?;
        ensure!(
            config.agent_token.len() >= 16,
            "agent_token: at least 16 characters"
        );
        ensure!(!config.admin_user.is_empty(), "admin_user is empty");
        ensure!(
            config.admin_password_hash.starts_with("$argon2id$"),
            "admin_password_hash: use `vigie hash-password`"
        );
        check_retention(config.retention_days)?;
        Ok(config)
    }
}

impl AgentConfig {
    pub fn load(path: &Path) -> Result<Self> {
        load(path, Self::parse)
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let config: Self = from_toml(raw)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        let agent = &self.agent;
        ensure!(
            is_valid_node_id(&agent.server_name),
            "server_name: at most 64 characters, only letters, digits, '-', '_' and '.'"
        );
        ensure!(!agent.token.trim().is_empty(), "token is empty");
        ensure!(
            (1..=3600).contains(&agent.collect_interval_sec),
            "collect_interval_sec must be between 1 and 3600"
        );
        ensure!(
            is_secure_hub_url(&agent.hub_url),
            "hub_url must use wss:// (ws:// is only accepted for the local machine)"
        );

        let mut names = HashSet::new();
        for check in &self.http_checks {
            ensure!(!check.name.is_empty(), "http_checks: empty name");
            ensure!(
                names.insert(&check.name),
                "http_checks: duplicate name: {}",
                check.name
            );
            check_url(&check.url).with_context(|| format!("http_checks: {}", check.name))?;
            ensure!(
                check.interval_sec > 0,
                "http_checks: interval_sec must be positive"
            );
        }
        Ok(())
    }
}

pub fn check_url(url: &Url) -> Result<()> {
    ensure!(url.has_host(), "url without a host");
    // The URL is sent to the hub and displayed.
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "url: credentials are not allowed"
    );
    match url.scheme() {
        "http" | "https" => {}
        "tcp" => ensure!(url.port().is_some(), "tcp:// url without a port"),
        other => bail!("unsupported scheme: {other}"),
    }
    Ok(())
}

/// The token travels in a header: never in clear text over the network.
fn is_secure_hub_url(url: &str) -> bool {
    if url.starts_with("wss://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("ws://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => authority,
    };
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC_EXAMPLE: &str = r#"
[agent]
server_name = "vps-production-01"
hub_url = "wss://vigie.domain.tld/ws/agent"
token = "psk_example_shared_key"
collect_interval_sec = 2

[autodiscover]
docker = true
pm2 = true
pterodactyl = true

[[http_checks]]
name = "Main site"
url = "https://domain.tld"
expected_status = 200
interval_sec = 30
"#;

    #[test]
    fn accepts_spec_example() {
        assert!(AgentConfig::parse(SPEC_EXAMPLE).is_ok());
    }

    #[test]
    fn hub_defaults_and_validation() {
        let minimal = "[hub]\nagent_token = \"0123456789abcdef\"\nadmin_user = \"admin\"\nadmin_password_hash = \"$argon2id$x\"";
        assert_eq!(HubConfig::parse(minimal).unwrap().retention_days, 7);
        for (from, to) in [("0123456789abcdef", "short"), ("$argon2id$x", "password")] {
            assert!(
                HubConfig::parse(&minimal.replace(from, to)).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn rejects_invalid_values() {
        for (from, to) in [
            ("vps-production-01", "a:b"),
            ("psk_example_shared_key", " "),
            ("collect_interval_sec = 2", "collect_interval_sec = 0"),
            ("interval_sec = 30", "interval_sec = 0"),
            ("wss://", "ws://"),
            ("https://domain.tld", "ftp://domain.tld"),
            ("https://domain.tld", "tcp://domain.tld"),
            ("https://domain.tld", "https://u:p@domain.tld"),
        ] {
            assert!(
                AgentConfig::parse(&SPEC_EXAMPLE.replace(from, to)).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn plaintext_only_to_loopback() {
        for ok in [
            "ws://localhost:8080/ws/agent",
            "ws://127.0.0.1",
            "ws://[::1]:80/x",
            "wss://a.b",
        ] {
            assert!(is_secure_hub_url(ok), "{ok}");
        }
        for bad in [
            "ws://a.b/x",
            "ws://localhost.a.b/",
            "ws://localhost:1@a.b/",
            "http://localhost",
        ] {
            assert!(!is_secure_hub_url(bad), "{bad}");
        }
    }

    #[test]
    fn parse_error_does_not_leak_token() {
        let raw = SPEC_EXAMPLE.replace("\"psk_example_shared_key\"", "psk_example_shared_key");
        let error = AgentConfig::parse(&raw)
            .err()
            .map(|e| format!("{e:#}"))
            .unwrap();
        assert!(!error.contains("psk_"), "{error}");
    }
}
