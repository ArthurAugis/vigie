//! Status pages, public or personal: no internal identifier and no incident details.
//! The browser computes the availability, in the time zone of the visitor.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Extension, Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::{
    Hub,
    api::{ApiError, MAINTENANCE},
    auth::CurrentUser,
    db, layout, unix_now,
};

const DAY: i64 = 86_400;

/// Services of a page. `?1`: its user, NULL for the public page.
macro_rules! on_page {
    ($columns:literal) => {
        concat!(
            "SELECT ",
            $columns,
            " FROM monitored_services s JOIN nodes n ON n.id = s.node_id
             LEFT JOIN websites w ON s.id = w.node_id || ':http:' || w.name
             WHERE CASE WHEN ?1 IS NULL THEN s.is_public = 1
                     ELSE s.id IN (SELECT service_id FROM followed_services WHERE user_id = ?1) END
                 AND (w.owner_id IS NULL OR w.owner_id IS ?1)
             ORDER BY coalesce(s.public_label, s.name)"
        )
    };
}

#[derive(Deserialize)]
pub struct Period {
    days: Option<u16>,
}

#[derive(Serialize)]
pub struct StatusPage {
    status: &'static str,
    /// Maintenance message, if any.
    maintenance: Option<String>,
    /// Period covered, in days.
    days: u16,
    /// In display order; those of a category follow each other.
    services: Vec<PublicService>,
    incidents: Vec<PublicIncident>,
}

#[derive(Serialize)]
struct PublicService {
    name: String,
    status: &'static str,
    /// Empty: none.
    category: String,
    monitored_since: i64,
    /// Over the period, from the most recent.
    outages: Vec<Outage>,
}

#[derive(Serialize)]
struct Outage {
    /// `None` when the whole server is down: its incident describes the machine.
    title: Option<String>,
    started_at: i64,
    resolved_at: Option<i64>,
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

pub async fn status(
    State(hub): State<Arc<Hub>>,
    Query(period): Query<Period>,
) -> Result<Json<StatusPage>, ApiError> {
    let mut page = build(&hub, None, &period).await?;
    page.maintenance = db::setting(&hub.db, MAINTENANCE).await?;
    Ok(Json(page))
}

/// Services followed by the reader.
pub async fn personal(
    State(hub): State<Arc<Hub>>,
    Extension(user): Extension<CurrentUser>,
    Query(period): Query<Period>,
) -> Result<Json<StatusPage>, ApiError> {
    Ok(Json(build(&hub, Some(user.id), &period).await?))
}

/// In alphabetical order. `user`: `None` for the public page.
pub async fn service_ids(db: &SqlitePool, user: Option<i64>) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(on_page!("s.id"))
        .bind(user)
        .fetch_all(db)
        .await
}

/// `user`: `None` for the public page.
async fn build(hub: &Hub, user: Option<i64>, period: &Period) -> Result<StatusPage, ApiError> {
    let rows: Vec<ServiceRow> = sqlx::query_as(on_page!(
        "s.id, s.node_id, coalesce(s.public_label, s.name) AS name, s.status,
             coalesce(w.created_at, n.created_at) AS monitored_since"
    ))
    .bind(user)
    .fetch_all(&hub.db)
    .await?;
    let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    let layout = layout::load(&hub.db, user, &ids).await?;
    let days = period.days.map_or(layout.days, layout::clamp_days);
    let mut rows: HashMap<_, _> = rows.into_iter().map(|row| (row.id.clone(), row)).collect();
    let rows: Vec<(String, ServiceRow)> = layout
        .groups
        .into_iter()
        .flat_map(|group| {
            group
                .services
                .into_iter()
                .map(move |id| (group.name.clone(), id))
        })
        .filter_map(|(category, id)| Some((category, rows.remove(&id)?)))
        .collect();
    let history: Vec<IncidentRow> = sqlx::query_as(
        "SELECT service_id, node_id, severity, title, started_at, resolved_at FROM incidents
         WHERE resolved_at IS NULL OR resolved_at > ? ORDER BY started_at DESC",
    )
    // One more day: the first one starts at midnight in the time zone of the visitor.
    .bind(unix_now() - (i64::from(days) + 1) * DAY)
    .fetch_all(&hub.db)
    .await?;

    let online: Vec<bool> = {
        let live = hub.live();
        rows.iter()
            .map(|(_, row)| live.contains_key(&row.node_id))
            .collect()
    };
    let mut services = Vec::new();
    let mut incidents = Vec::new();
    for ((category, row), online) in rows.iter().zip(online) {
        let related: Vec<_> = history
            .iter()
            .filter(|incident| incident.affects(row))
            .collect();
        services.push(PublicService {
            name: row.name.clone(),
            status: match row.status.as_str() {
                "running" if online => "operational",
                "pending" => "pending",
                _ => "offline",
            },
            category: category.clone(),
            monitored_since: row.monitored_since,
            // Only a critical incident counts as downtime.
            outages: related
                .iter()
                .filter(|incident| incident.severity == "critical")
                .map(|incident| Outage {
                    title: incident.service_id.as_ref().map(|_| incident.title.clone()),
                    started_at: incident.started_at,
                    resolved_at: incident.resolved_at,
                })
                .collect(),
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
        days,
        services,
        incidents,
    })
}
