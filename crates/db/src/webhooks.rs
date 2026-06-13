//! Webhook persistence: the [`WebhookRow`] shape and the [`Webhooks`] repository.
//!
//! Persistence goes through the backend-agnostic [`crate::Database`] port (not a
//! concrete `PgPool`), like the `fields`/`resources` repositories, so it depends
//! only on the port. `secret` is read back from the column for delivery-time
//! signing but is `#[serde(skip_serializing)]` — it can never leak through a
//! serialized response.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use kernel::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt};

/// A webhook row.
///
/// Deserialized from the `Database` port's `to_jsonb(row)` projection, so
/// `secret` is read back from the column for delivery-time signing. It is
/// `#[serde(skip_serializing)]` — deserialized in, but never written out.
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

/// Encode a jsonb-column value for the [`crate::Database`] port: serialize to
/// text so it binds as a string and re-parses under an explicit `$n::jsonb` cast
/// (the port binds bare scalars as native types, which a `jsonb` column rejects).
/// `None` becomes a SQL NULL.
fn jsonb_param(value: Option<&Value>) -> Value {
    value.map_or(Value::Null, |v| Value::String(v.to_string()))
}

/// Query builder over the `webhooks` table. Cheap to construct per request.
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
            .query_as::<WebhookRow>("SELECT to_jsonb(w) FROM webhooks w ORDER BY w.name", &[])
            .await?;
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<WebhookRow>> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "SELECT to_jsonb(w) FROM webhooks w WHERE w.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateWebhook) -> Result<WebhookRow> {
        let rows = self
            .db
            .query_as::<WebhookRow>(
                "WITH inserted AS (
                     INSERT INTO webhooks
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
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdateWebhook) -> Result<Option<WebhookRow>> {
        let headers_set = input.headers.is_some();
        let headers_value = input.headers.unwrap_or(None);
        let retry_set = input.retry_config.is_some();
        let retry_value = input.retry_config.unwrap_or(None);
        let field_ids_set = input.field_ids.is_some();
        let field_ids_value = input.field_ids.unwrap_or(None);

        let rows = self
            .db
            .query_as::<WebhookRow>(
                "WITH updated AS (
                     UPDATE webhooks SET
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
                "DELETE FROM webhooks WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
