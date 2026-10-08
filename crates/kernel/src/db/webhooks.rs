//! Webhook persistence: the [`WebhookRow`] shape and the [`Webhooks`] repository,
//! built on the backend-agnostic [`crate::db::Database`] port. `secret` is read back
//! for delivery-time signing but is `#[serde(skip_serializing)]`, so it can
//! never leak through a serialized response.

use std::sync::Arc;

use crate::Result;
use crate::types::Patch;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt};

/// A webhook row, deserialized from the `Database` port's `to_jsonb(row)`
/// projection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookRow {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: bool,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
    #[serde(skip_serializing)]
    pub secret: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Insert input. `enabled` falls back to the column default (`true`) via
/// `COALESCE` at write time when `None`.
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

/// Partial update. `headers`/`retry_config`/`field_ids` are nullable JSON
/// columns, so each uses [`Patch`] to distinguish "leave untouched" from
/// "set NULL".
#[derive(Debug, Clone, Default)]
pub struct UpdateWebhook {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub enabled: Option<bool>,
    pub headers: Patch<Value>,
    pub retry_config: Patch<Value>,
    pub field_ids: Patch<Value>,
}

/// Encode a jsonb-column value for the [`crate::db::Database`] port: objects and
/// arrays already bind natively as jsonb, so only scalars need the
/// `$n::jsonb` round trip through text. `None` becomes SQL NULL.
fn jsonb_param(value: Option<&Value>) -> Value {
    match value {
        None => Value::Null,
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
        Some(v) => Value::String(v.to_string()),
    }
}

/// Query builder over the `webhooks` table.
#[derive(Clone)]
pub struct Webhooks {
    db: Arc<dyn Database>,
}

impl Webhooks {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self) -> Result<Vec<WebhookRow>> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "SELECT to_jsonb(w) FROM metadata_webhooks w ORDER BY w.name",
                &[],
            )
            .await?;
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<WebhookRow>> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "SELECT to_jsonb(w) FROM metadata_webhooks w WHERE w.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up a webhook by its unique name.
    pub async fn find_by_name(&self, name: &str) -> Result<Option<WebhookRow>> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "SELECT to_jsonb(w) FROM metadata_webhooks w WHERE w.name = $1",
                &[json!(name)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateWebhook) -> Result<WebhookRow> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_webhooks
                         (name, url, event_pattern, enabled, headers, retry_config, field_ids)
                     VALUES
                         ($1, $2, $3, COALESCE($4::boolean, true), $5::jsonb, $6::jsonb, $7::jsonb)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.url),
                    json!(input.event_pattern),
                    json!(input.enabled),
                    jsonb_param(input.headers.as_ref()),
                    jsonb_param(input.retry_config.as_ref()),
                    jsonb_param(input.field_ids.as_ref()),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdateWebhook) -> Result<Option<WebhookRow>> {
        let (headers_set, headers_value) = input.headers.into_sql();
        let (retry_set, retry_value) = input.retry_config.into_sql();
        let (field_ids_set, field_ids_value) = input.field_ids.into_sql();

        let rows = self
            .db
            .query_as::<WebhookRow>(
                "WITH updated AS (
                     UPDATE metadata_webhooks SET
                         url           = COALESCE($2, url),
                         event_pattern = COALESCE($3, event_pattern),
                         enabled       = COALESCE($4::boolean, enabled),
                         headers       = CASE WHEN $5 THEN $6::jsonb ELSE headers END,
                         retry_config  = CASE WHEN $7 THEN $8::jsonb ELSE retry_config END,
                         field_ids     = CASE WHEN $9 THEN $10::jsonb ELSE field_ids END,
                         updated_at    = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(input.url),
                    json!(input.event_pattern),
                    json!(input.enabled),
                    json!(headers_set),
                    jsonb_param(headers_value.as_ref()),
                    json!(retry_set),
                    jsonb_param(retry_value.as_ref()),
                    json!(field_ids_set),
                    jsonb_param(field_ids_value.as_ref()),
                ],
            )
            .await?;

        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_webhooks WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
