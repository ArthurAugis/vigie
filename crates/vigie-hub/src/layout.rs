//! Presentation of a status page: categories, order of the services and default period.

use std::{collections::HashSet, sync::Arc};

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::{Hub, api::ApiError, auth::CurrentUser, db, public};

/// Key in `admin_config`, as JSON.
const SETTING: &str = "public_layout";
const MAX_DAYS: u16 = 365;
const MAX_GROUPS: usize = 50;
const MAX_NAME_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Period shown until the visitor picks another one.
    pub days: u16,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// Empty for the services without a category.
    pub name: String,
    /// Service IDs, in display order.
    pub services: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            days: 30,
            groups: Vec::new(),
        }
    }
}

impl Layout {
    /// Keeps the services of the page only, once each. New ones come last, without a category.
    fn arrange(&mut self, on_page: &[String]) {
        let mut missing: HashSet<&String> = on_page.iter().collect();
        for group in &mut self.groups {
            group.services.retain(|id| missing.remove(id));
        }
        if !self.groups.iter().any(|group| group.name.is_empty()) {
            self.groups.push(Group {
                name: String::new(),
                services: Vec::new(),
            });
        }
        let added = on_page.iter().filter(|id| missing.contains(id)).cloned();
        if let Some(group) = self.groups.iter_mut().find(|group| group.name.is_empty()) {
            group.services.extend(added);
        }
    }
}

pub fn clamp_days(days: u16) -> u16 {
    days.clamp(1, MAX_DAYS)
}

/// `user`: `None` for the public page. `on_page`: its services, in alphabetical order.
pub async fn load(db: &SqlitePool, user: Option<i64>, on_page: &[String]) -> sqlx::Result<Layout> {
    let json: Option<String> = match user {
        Some(user) => {
            sqlx::query_scalar("SELECT status_layout FROM users WHERE id = ?")
                .bind(user)
                .fetch_one(db)
                .await?
        }
        None => db::setting(db, SETTING).await?,
    };
    // Unreadable: the default presentation is better than no page.
    let mut layout: Layout = json
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    layout.arrange(on_page);
    Ok(layout)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    Public,
    Personal,
}

impl Page {
    fn user(self, reader: CurrentUser) -> Option<i64> {
        match self {
            Self::Public => None,
            Self::Personal => Some(reader.id),
        }
    }
}

pub async fn show(
    State(hub): State<Arc<Hub>>,
    Extension(reader): Extension<CurrentUser>,
    Path(page): Path<Page>,
) -> Result<Json<Layout>, ApiError> {
    let user = page.user(reader);
    let on_page = public::service_ids(&hub.db, user).await?;
    Ok(Json(load(&hub.db, user, &on_page).await?))
}

pub async fn update(
    State(hub): State<Arc<Hub>>,
    Extension(reader): Extension<CurrentUser>,
    Path(page): Path<Page>,
    Json(mut layout): Json<Layout>,
) -> Result<StatusCode, ApiError> {
    let invalid = |message| Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message));
    if layout.days != clamp_days(layout.days) {
        return invalid("the period must be between 1 and 365 days");
    }
    if layout.groups.len() > MAX_GROUPS {
        return invalid("too many categories");
    }
    for group in &mut layout.groups {
        group.name = group.name.trim().to_owned();
        if group.name.chars().count() > MAX_NAME_CHARS {
            return invalid("category name too long");
        }
    }
    let user = page.user(reader);
    layout.arrange(&public::service_ids(&hub.db, user).await?);
    let json = serde_json::to_string(&layout).map_err(ApiError::internal)?;
    match user {
        Some(user) => {
            sqlx::query("UPDATE users SET status_layout = ? WHERE id = ?")
                .bind(json)
                .bind(user)
                .execute(&hub.db)
                .await?;
        }
        None => db::set_setting(&hub.db, SETTING, &json).await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str, services: &[&str]) -> Group {
        Group {
            name: name.to_owned(),
            services: services.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn arrange_drops_unknown_and_duplicates_and_adds_new() {
        let on_page = ["a", "b", "c", "d"].map(str::to_owned);
        let mut layout = Layout {
            days: 7,
            groups: vec![group("Sites", &["c", "gone", "a"]), group("Games", &["a"])],
        };
        layout.arrange(&on_page);
        let expected = [
            group("Sites", &["c", "a"]),
            group("Games", &[]),
            group("", &["b", "d"]),
        ];
        assert_eq!(layout.groups, expected);
        layout.arrange(&on_page);
        assert_eq!(layout.groups, expected);
    }
}
