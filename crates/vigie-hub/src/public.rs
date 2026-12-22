//! Status pages, public or personal: no internal identifier and no incident details.

use std::sync::Arc;

use axum::{Extension, Json, extract::State};
use serde::Serialize;
use sqlx::FromRow;

use crate::{
    Hub,
    api::{ApiError, MAINTENANCE},
    auth::CurrentUser,
    db, unix_now,
};

const DAY: i64 = 86_400;
const HISTORY_DAYS: i64 = 30;

#[derive(Serialize)]
pub struct StatusPage {
    status: &'static str,
    /// Maintenance message, if any.
    maintenance: Option<String>,
    services: Vec<PublicService>,
    incidents: Vec<PublicIncident>,
}

#[derive(Serialize)]
struct PublicService {
    name: String,
    status: &'static str,
    /// Availability over 30 days, from 0 to 1.
    uptime: f64,
    /// From the oldest day to today; `null` before monitoring started.
    days: Vec<Option<f64>>,
}

#[derive(Serialize)]
struct PublicIncident {
    service: String,
    severity: String,
    title: String,
    started_at: i64,
}

#[derive(FromRow)]
struct ServiceRow {
    id: String,
    node_id: String,
    name: String,
    status: String,
    monitored_since: i64,
}

#[derive(FromRow)]
struct IncidentRow {
    service_id: Option<String>,
    node_id: Option<String>,
    severity: String,
    title: String,
    started_at: i64,
    resolved_at: Option<i64>,
}

impl IncidentRow {
    /// An incident without a service affects all those of the node.
    fn affects(&self, service: &ServiceRow) -> bool {
        match &self.service_id {
            Some(id) => *id == service.id,
            None => self.node_id.as_ref() == Some(&service.node_id),
        }
    }
}

pub async fn status(State(hub): State<Arc<Hub>>) -> Result<Json<StatusPage>, ApiError> {
    let mut page = build(&hub, None).await?;
    page.maintenance = db::setting(&hub.db, MAINTENANCE).await?;
    Ok(Json(page))
}

/// Services followed by the reader.
pub async fn personal(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Json<StatusPage>, ApiError> {
    Ok(Json(build(&hub, Some(user.id)).await?))
}

/// `user`: `None` for the public page.
async fn build(hub: &Hub, user: Option<i64>) -> Result<StatusPage, ApiError> {
    let now = unix_now();
    let rows: Vec<ServiceRow> = sqlx::query_as(
        "SELECT s.id, s.node_id, coalesce(s.public_label, s.name) AS name, s.status,
             coalesce(w.created_at, n.created_at) AS monitored_since
         FROM monitored_services s JOIN nodes n ON n.id = s.node_id
         LEFT JOIN websites w ON s.id = w.node_id || ':http:' || w.name
         WHERE CASE WHEN ?1 IS NULL THEN s.is_public = 1
                 ELSE s.id IN (SELECT service_id FROM followed_services WHERE user_id = ?1) END
             AND (w.owner_id IS NULL OR w.owner_id IS ?1)
         ORDER BY 3",
    )
    .bind(user)
    .fetch_all(&hub.db)
    .await?;
    let history: Vec<IncidentRow> = sqlx::query_as(
        "SELECT service_id, node_id, severity, title, started_at, resolved_at FROM incidents
         WHERE resolved_at IS NULL OR resolved_at > ? ORDER BY started_at DESC",
    )
    .bind(now - HISTORY_DAYS * DAY)
    .fetch_all(&hub.db)
    .await?;

    let online: Vec<bool> = {
        let live = hub.live();
        rows.iter()
            .map(|row| live.contains_key(&row.node_id))
            .collect()
    };
    let mut services = Vec::new();
    let mut incidents = Vec::new();
    for (row, online) in rows.iter().zip(online) {
        let related: Vec<_> = history
            .iter()
            .filter(|incident| incident.affects(row))
            .collect();
        // Only a critical incident counts as downtime.
        let outages: Vec<_> = related
            .iter()
            .filter(|incident| incident.severity == "critical")
            .map(|incident| (incident.started_at, incident.resolved_at.unwrap_or(now)))
            .collect();
        services.push(PublicService {
            name: row.name.clone(),
            status: match row.status.as_str() {
                "running" if online => "operational",
                "pending" => "pending",
                _ => "offline",
            },
            uptime: uptime(
                &outages,
                row.monitored_since.max(now - HISTORY_DAYS * DAY),
                now,
            ),
            days: daily_uptime(&outages, row.monitored_since, now),
        });
        // The title of a node incident describes the machine, not the service.
        incidents.extend(
            related
                .iter()
                .filter(|incident| incident.resolved_at.is_none() && incident.service_id.is_some())
                .map(|incident| PublicIncident {
                    service: row.name.clone(),
                    severity: incident.severity.clone(),
                    title: incident.title.clone(),
                    started_at: incident.started_at,
                }),
        );
    }
    let down = services
        .iter()
        .filter(|service| service.status == "offline")
        .count();
    let status = match down {
        0 => "operational",
        n if n == services.len() => "offline",
        _ => "degraded",
    };
    Ok(StatusPage {
        maintenance: None,
        status,
        services,
        incidents,
    })
}

/// Share of [from, to] outside of any outage, since outages can overlap.
fn uptime(outages: &[(i64, i64)], from: i64, to: i64) -> f64 {
    if to <= from {
        return 1.0;
    }
    let mut outages: Vec<_> = outages.to_vec();
    outages.sort_unstable();
    let (mut down, mut covered) = (0, from);
    for (start, end) in outages {
        let (start, end) = (start.max(covered), end.min(to));
        if end > start {
            down += end - start;
            covered = end;
        }
    }
    1.0 - down as f64 / (to - from) as f64
}

/// Per UTC day.
fn daily_uptime(outages: &[(i64, i64)], since: i64, now: i64) -> Vec<Option<f64>> {
    let today = now - now.rem_euclid(DAY);
    (0..HISTORY_DAYS)
        .rev()
        .map(|age| {
            let start = today - age * DAY;
            let end = (start + DAY).min(now);
            (since < start + DAY).then(|| uptime(outages, start.max(since), end))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_merges_and_clips() {
        assert_eq!(uptime(&[], 0, 100), 1.0);
        assert_eq!(uptime(&[(10, 30), (20, 40)], 0, 100), 0.7);
        assert_eq!(uptime(&[(10, 40), (20, 30)], 0, 100), 0.7);
        assert_eq!(uptime(&[(-50, 25), (90, 500)], 0, 100), 0.65);
        assert_eq!(uptime(&[(0, 10)], 5, 5), 1.0);
    }

    #[test]
    fn days_before_monitoring_are_unknown() {
        let now = 100 * DAY + DAY / 2;
        // Monitored since noon two days ago, down all day yesterday.
        let days = daily_uptime(&[(99 * DAY, 100 * DAY)], 98 * DAY + DAY / 2, now);
        assert_eq!(days.len(), 30);
        assert_eq!(days[26..], [None, Some(1.0), Some(0.0), Some(1.0)]);
    }
}
