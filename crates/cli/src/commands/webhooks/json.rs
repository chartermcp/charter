//! `--json` output shapes for `charter webhooks`.
//!
//! Dedicated wrappers so a listing never includes the signing secret, even
//! though the row type carries one for delivery.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;

/// `--json` shape for `webhooks ls`.
#[derive(Serialize)]
pub(super) struct WebhookListItem<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
    pub url: &'a str,
    pub event_pattern: &'a str,
    pub enabled: bool,
}

impl<'a> From<&'a database::db::WebhookRow> for WebhookListItem<'a> {
    fn from(row: &'a database::db::WebhookRow) -> Self {
        Self {
            id: row.id,
            name: &row.name,
            url: &row.url,
            event_pattern: &row.event_pattern,
            enabled: row.enabled,
        }
    }
}

/// `--json` shape for `webhooks view`, `create`, `update`, `enable`, and
/// `disable`. The signing secret is absent on purpose.
#[derive(Serialize)]
pub(super) struct WebhookView<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
    pub url: &'a str,
    pub event_pattern: &'a str,
    pub enabled: bool,
    pub headers: &'a Option<Value>,
    pub retry_config: &'a Option<Value>,
    pub field_ids: &'a Option<Value>,
    pub created_at: &'a DateTime<Utc>,
    pub updated_at: &'a DateTime<Utc>,
}

impl<'a> From<&'a database::db::WebhookRow> for WebhookView<'a> {
    fn from(row: &'a database::db::WebhookRow) -> Self {
        Self {
            id: row.id,
            name: &row.name,
            url: &row.url,
            event_pattern: &row.event_pattern,
            enabled: row.enabled,
            headers: &row.headers,
            retry_config: &row.retry_config,
            field_ids: &row.field_ids,
            created_at: &row.created_at,
            updated_at: &row.updated_at,
        }
    }
}

/// `--json` shape for `webhooks delete`.
#[derive(Serialize)]
pub(super) struct WebhookDeleted<'a> {
    pub id: uuid::Uuid,
    pub name: &'a str,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample() -> database::db::WebhookRow {
        serde_json::from_value(json!({
            "id": NIL_ID,
            "name": "posts-hook",
            "url": "https://hooks.example.com/posts",
            "event_pattern": "posts.*",
            "enabled": true,
            "headers": {"Authorization": "Bearer x"},
            "retry_config": null,
            "field_ids": ["title"],
            "secret": "do-not-print",
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    #[test]
    fn a_listing_omits_the_signing_secret() {
        let row = sample();
        let value = serde_json::to_value(WebhookListItem::from(&row)).unwrap();
        let object = value.as_object().unwrap();

        assert!(object.get("secret").is_none(), "{value}");
        assert_eq!(object["name"], json!("posts-hook"));
        assert_eq!(object["enabled"], json!(true));
    }

    #[test]
    fn a_view_omits_the_signing_secret_and_keeps_the_rest() {
        let row = sample();
        let value = serde_json::to_value(WebhookView::from(&row)).unwrap();
        let object = value.as_object().unwrap();

        assert!(object.get("secret").is_none(), "{value}");
        assert_eq!(object["url"], json!("https://hooks.example.com/posts"));
        assert_eq!(object["headers"]["Authorization"], json!("Bearer x"));
        assert_eq!(object["field_ids"], json!(["title"]));
    }
}
