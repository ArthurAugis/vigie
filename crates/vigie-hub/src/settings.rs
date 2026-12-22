//! Settings changed in the panel. Until the first change, those of `hub.toml` apply.

use std::sync::Arc;

use anyhow::Context;
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use url::Url;
use vigie_common::config::{AlertsConfig, HubConfig, check_retention};

use crate::{Hub, api::ApiError, db, lock};

/// Key in `admin_config`, as JSON.
const SETTING: &str = "settings";
const MAX_GRACE_SEC: u32 = 3600;

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub alerts: AlertsConfig,
    pub retention_days: u32,
}

pub async fn load(db: &SqlitePool, config: &HubConfig) -> anyhow::Result<Settings> {
    match db::setting(db, SETTING).await? {
        Some(json) => serde_json::from_str(&json).context("unreadable settings"),
        None => Ok(Settings {
            alerts: config.alerts.clone(),
            retention_days: config.retention_days,
        }),
    }
}

/// What the panel shows: the webhook is a secret, only its presence is known.
#[derive(Serialize)]
pub struct Visible {
    webhook_set: bool,
    grace_sec: u32,
    cpu_percent: f64,
    ram_percent: f64,
    disk_percent: f64,
    retention_days: u32,
}

impl From<Settings> for Visible {
    fn from(settings: Settings) -> Self {
        let alerts = settings.alerts;
        Self {
            webhook_set: alerts.discord_webhook.is_some(),
            grace_sec: alerts.grace_sec,
            cpu_percent: alerts.cpu_percent,
            ram_percent: alerts.ram_percent,
            disk_percent: alerts.disk_percent,
            retention_days: settings.retention_days,
        }
    }
}

/// Missing fields keep their value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    /// Empty string: no more notifications.
    discord_webhook: Option<String>,
    grace_sec: Option<u32>,
    cpu_percent: Option<f64>,
    ram_percent: Option<f64>,
    disk_percent: Option<f64>,
    retention_days: Option<u32>,
}

impl Update {
    fn apply(self, mut settings: Settings) -> anyhow::Result<Settings> {
        let alerts = &mut settings.alerts;
        if let Some(raw) = self.discord_webhook {
            let raw = raw.trim();
            alerts.discord_webhook = if raw.is_empty() {
                None
            } else {
                Some(Url::parse(raw).context("webhook")?)
            };
        }
        alerts.grace_sec = self.grace_sec.unwrap_or(alerts.grace_sec);
        alerts.cpu_percent = self.cpu_percent.unwrap_or(alerts.cpu_percent);
        alerts.ram_percent = self.ram_percent.unwrap_or(alerts.ram_percent);
        alerts.disk_percent = self.disk_percent.unwrap_or(alerts.disk_percent);
        anyhow::ensure!(
            alerts.grace_sec <= MAX_GRACE_SEC,
            "the delay must be at most {MAX_GRACE_SEC} seconds"
        );
        alerts.validate()?;
        settings.retention_days = self.retention_days.unwrap_or(settings.retention_days);
        check_retention(settings.retention_days)?;
        Ok(settings)
    }
}

pub async fn update(
    State(hub): State<Arc<Hub>>,
    Json(update): Json<Update>,
) -> Result<StatusCode, ApiError> {
    let current = lock(&hub.settings).clone();
    let settings = update
        .apply(current)
        .map_err(|e| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    let json = serde_json::to_string(&settings).map_err(ApiError::internal)?;
    db::set_setting(&hub.db, SETTING, &json).await?;
    *lock(&hub.settings) = settings;
    Ok(StatusCode::NO_CONTENT)
}
