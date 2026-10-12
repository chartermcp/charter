//! Ledger subjects for CLI mutations. There is no signed-in user; the subject
//! is the command that wrote the row.

use kernel::db::WebhookRow;
use kernel::db::auth::{ApiKeyRow, UserRow};
use kernel::ledger::{Activity, Entity};
use serde_json::{Map, Value, json};

/// Build a ledger for `pool` and tag rows as coming from `command`.
pub(crate) fn for_pool(pool: &kernel::db::Pool, command: &str) -> Activity {
    Activity::new(
        kernel::ledger::ledger_for_pool(pool, otel::noop()),
        Entity {
            kind: "cli".to_owned(),
            id: command.to_owned(),
            label: None,
        },
        "cli",
    )
}

pub(crate) async fn user(activity: &Activity, action: &str, row: &UserRow) {
    let side = if action.ends_with("deleted") {
        "before"
    } else {
        "after"
    };
    activity
        .record(
            action,
            Entity {
                kind: "user".to_owned(),
                id: row.id.to_string(),
                label: Some(row.email.clone()),
            },
            sided(
                side,
                json!({
                    "id": row.id,
                    "email": row.email,
                    "name": row.name,
                    "role": row.role,
                    "banned": row.banned,
                }),
            ),
        )
        .await;
}

pub(crate) async fn admin(activity: &Activity, action: &str, row: &UserRow) {
    activity
        .record(
            action,
            Entity {
                kind: "user".to_owned(),
                id: row.id.to_string(),
                label: Some(row.email.clone()),
            },
            json!({
                "email": row.email,
                "adminSince": row.admin_since,
            }),
        )
        .await;
}

pub(crate) async fn api_key(activity: &Activity, action: &str, row: &ApiKeyRow) {
    let side = if action.ends_with("deleted") {
        "before"
    } else {
        "after"
    };
    activity
        .record(
            action,
            Entity {
                kind: "api_key".to_owned(),
                id: row.id.to_string(),
                label: row.name.clone(),
            },
            sided(
                side,
                json!({
                    "id": row.id,
                    "name": row.name,
                    "tokenPrefix": row.token_prefix,
                    "userId": row.user_id,
                }),
            ),
        )
        .await;
}

/// Id-only revoke, used when the key row was already deleted.
pub(crate) async fn api_key_id(activity: &Activity, id: uuid::Uuid) {
    activity
        .record(
            "api_key.deleted",
            Entity {
                kind: "api_key".to_owned(),
                id: id.to_string(),
                label: None,
            },
            json!({ "before": { "id": id } }),
        )
        .await;
}

pub(crate) async fn webhook(activity: &Activity, action: &str, row: &WebhookRow) {
    let side = if action.ends_with("deleted") {
        "before"
    } else {
        "after"
    };
    activity
        .record(
            action,
            Entity {
                kind: "webhook".to_owned(),
                id: row.id.to_string(),
                label: Some(row.name.clone()),
            },
            sided(
                side,
                json!({
                    "id": row.id,
                    "name": row.name,
                    "url": row.url,
                    "eventPattern": row.event_pattern,
                    "enabled": row.enabled,
                }),
            ),
        )
        .await;
}

fn sided(side: &str, body: Value) -> Value {
    let mut data = Map::new();
    data.insert(side.to_owned(), body);
    Value::Object(data)
}
