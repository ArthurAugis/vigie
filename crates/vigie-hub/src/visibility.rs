//! Private websites: what each user may see of the live measurements.

use std::collections::{HashMap, HashSet};

use axum::extract::ws::Utf8Bytes;
use sqlx::SqlitePool;
use tracing::error;

use crate::{Event, Hub, Telemetry, api::ApiError, api::unknown_service, lock};

/// Owner of each private service, by service ID. The entry of a deleted website stays: its
/// last reading may still be on the way.
pub type Owners = HashMap<String, i64>;

/// Event for the browsers, serialized once per audience.
pub struct Broadcast {
    /// `None`: only concerns the owners.
    shared: Option<Utf8Bytes>,
    owners: HashMap<i64, Utf8Bytes>,
}

impl Broadcast {
    pub fn for_user(&self, user: i64) -> Option<&Utf8Bytes> {
        self.owners.get(&user).or(self.shared.as_ref())
    }
}

pub async fn load(db: &SqlitePool) -> sqlx::Result<Owners> {
    let rows: Vec<(String, i64)> = sqlx::query_as("SELECT id, owner_id FROM private_services")
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().collect())
}

/// A private service of someone else does not exist, as far as `user` can tell.
pub async fn check(db: &SqlitePool, user: i64, service: &str) -> Result<(), ApiError> {
    let visible: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM monitored_services WHERE id = ?1
             AND id NOT IN (SELECT id FROM private_services WHERE owner_id <> ?2)",
    )
    .bind(service)
    .bind(user)
    .fetch_optional(db)
    .await?;
    visible.map(drop).ok_or_else(unknown_service)
}

impl Telemetry {
    /// Without the private websites, except those of `user`.
    pub fn visible_to(&self, node: &str, user: Option<i64>, owners: &Owners) -> Self {
        let mut telemetry = self.clone();
        telemetry.http_results.retain(|check| {
            // Those of `agent.toml` are never private.
            let owner = check
                .managed
                .then(|| owners.get(&format!("{node}:http:{}", check.name)))
                .flatten();
            owner.is_none_or(|owner| Some(*owner) == user)
        });
        telemetry
    }
}

impl Hub {
    pub fn owner(&self, service: &str) -> Option<i64> {
        lock(&self.owners).get(service).copied()
    }

    pub fn set_owner(&self, service: String, owner: Option<i64>) {
        let mut owners = lock(&self.owners);
        match owner {
            Some(owner) => owners.insert(service, owner),
            None => owners.remove(&service),
        };
    }

    /// `owner`: only this user receives the event.
    pub fn publish(&self, event: &Event, owner: Option<i64>) {
        if self.events.receiver_count() == 0 {
            return;
        }
        let mut message = Broadcast {
            shared: None,
            owners: HashMap::new(),
        };
        match (event, owner) {
            (
                Event::Telemetry {
                    node_id,
                    status,
                    telemetry,
                    recent_errors,
                },
                _,
            ) => {
                let owners = lock(&self.owners).clone();
                let users: HashSet<i64> = owners.values().copied().collect();
                let copy = |user| {
                    json(&Event::Telemetry {
                        node_id,
                        status,
                        telemetry: &telemetry.visible_to(node_id, user, &owners),
                        recent_errors,
                    })
                };
                message.shared = copy(None);
                message.owners = users
                    .into_iter()
                    .filter_map(|user| Some((user, copy(Some(user))?)))
                    .collect();
            }
            (_, Some(owner)) => message.owners.extend(json(event).map(|json| (owner, json))),
            (_, None) => message.shared = json(event),
        }
        // Only fails if the last browser has just left.
        let _ = self.events.send(message.into());
    }
}

fn json(event: &Event) -> Option<Utf8Bytes> {
    serde_json::to_string(event)
        .inspect_err(|e| error!("event cannot be serialized: {e}"))
        .ok()
        .map(Into::into)
}
