//! Domain + persistence types for a webhook.
//!
//! [`WebhookRow`] is the row as it lives in Postgres. [`CreateWebhook`] and
//! [`UpdateWebhook`] are the inputs the [`Webhooks`](crate::Webhooks)
//! repository accepts — JSON columns (`headers`, `retry_config`, `field_ids`)
//! are passed through as raw [`serde_json::Value`] so this layer stays
//! agnostic about their wire shape (the HTTP layer in `inputs` owns that).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

/// A webhook row.
///
/// `secret` is read from the column for delivery-time signing but is
/// `#[serde(skip)]`ped so it never leaks through a serialized response; the
/// HTTP handlers build their `attributes` object explicitly regardless.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct WebhookRow {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: bool,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
    #[serde(skip)]
    pub secret: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Insert input. `enabled` is `Option` so a missing value falls back to the
/// column default (`true`) via `COALESCE` at write time.
#[derive(Debug, Clone, Default)]
pub struct CreateWebhook {
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: Option<bool>,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
}

/// Partial update. Outer `Some` = "write this column"; for the nullable JSON
/// columns the inner `Option` distinguishes `Some(None)` (set SQL `NULL`) from
/// `None` (leave untouched).
#[allow(clippy::option_option)] // outer Some = "update this column"; inner Option = SQL NULL
#[derive(Debug, Clone, Default)]
pub struct UpdateWebhook {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub enabled: Option<bool>,
    pub headers: Option<Option<Value>>,
    pub retry_config: Option<Option<Value>>,
    pub field_ids: Option<Option<Value>>,
}
