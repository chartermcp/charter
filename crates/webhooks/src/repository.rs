//! CRUD for the `webhooks` table over the backend-agnostic [`db::Database`] port.
//!
//! Moved verbatim from the `db` crate as part of the webhooks bounded-context
//! extraction, then ported off a concrete `PgPool` onto [`db::Database`] (like
//! the `resources`/`fields` repositories) so the same code runs on the native
//! Postgres binary and the Cloudflare Worker. Errors still classify through
//! `db`'s `Result`/`Error` (unique/FK/etc.) so behavior stays consistent with
//! the rest of the app.

use std::sync::Arc;

use db::{Database, DatabaseError, DatabaseExt, Result};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::types::{CreateWebhook, UpdateWebhook, WebhookRow};

/// Encode a jsonb-column value for the [`db::Database`] port: serialize to text
/// so it binds as a string and re-parses under an explicit `$n::jsonb` cast (the
/// port binds bare scalars as native types, which a `jsonb` column rejects).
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
