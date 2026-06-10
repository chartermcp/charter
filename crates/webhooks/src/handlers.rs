//! Admin CRUD handlers for `/webhooks`.
//!
//! Each handler extracts the [`db::Database`] port (via `State`, so the crate
//! composes into any app state that can yield one) for the repository, plus a
//! [`db::Pool`] on the mutating handlers for the ledger audit. It runs the
//! repository and returns a JSON:API document built with the shared
//! [`validation`] helpers. Inputs are parsed + validated by the
//! [`Valid`](validation::Valid) extractor.

use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{Actor, AppendRecord, Database, Entity, Ledger, Pool, PostgresLedger};
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, Valid, resource};

use crate::error::Error;
use crate::inputs::{CreateWebhookInput, RetryConfigInput, UpdateWebhookInput};
use crate::repository::Webhooks;
use crate::types::{CreateWebhook, UpdateWebhook, WebhookRow};

/// Append a best-effort audit entry for a webhook mutation. The subject is the
/// admin resolved by the parent router and stashed as a [`db::Actor`] request
/// extension. `after` is the secret-free JSON:API view of the row (never the
/// raw row, which carries `secret`). Ledger failures are logged and swallowed.
async fn audit(pool: &Pool, actor: Option<Actor>, action: &str, id: String, after: Option<Value>) {
    let result = PostgresLedger::new(pool.clone())
        .append(AppendRecord {
            action: action.to_owned(),
            subject: actor.map(|a| a.0),
            object: Some(Entity {
                kind: "webhook".to_owned(),
                id,
                label: None,
            }),
            data: after.map(|v| json!({ "after": v })),
            ..Default::default()
        })
        .await;
    if let Err(err) = result {
        tracing::warn!(error = %err, action, "ledger append failed");
    }
}

/// Build the JSON:API resource object for a row. `secret` is intentionally
/// never included.
fn to_resource(w: &WebhookRow) -> Value {
    resource(
        crate::TYPE_NAME,
        w.id,
        json!({
            "name": w.name,
            "url": w.url,
            "event_pattern": w.event_pattern,
            "enabled": w.enabled,
            "headers": w.headers,
            "retry_config": w.retry_config,
            "field_ids": w.field_ids,
            "created_at": w.created_at,
            "updated_at": w.updated_at,
        }),
    )
}

/// Store the wire retry-config as the camelCase jsonb shape the rest of the
/// system expects.
fn retry_config_to_value(rc: &RetryConfigInput) -> Value {
    json!({
        "maxAttempts": rc.max_attempts,
        "backoffMultiplier": rc.backoff_multiplier,
        "initialDelayMs": rc.initial_delay_ms,
        "maxDelayMs": rc.max_delay_ms,
    })
}

pub(crate) async fn index(State(db): State<Arc<dyn Database>>) -> Result<impl IntoResponse, Error> {
    let rows = Webhooks::new(db).list().await?;
    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Ok(Document::new(data))
}

pub(crate) async fn show(
    State(db): State<Arc<dyn Database>>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, Error> {
    let row = Webhooks::new(db).get(id).await?.ok_or(Error::NotFound)?;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn store(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateWebhookInput>,
) -> Result<impl IntoResponse, Error> {
    let headers = match body.headers.as_ref() {
        Some(h) => Some(serde_json::to_value(h)?),
        None => None,
    };
    let retry_config = body.retry_config.as_ref().map(retry_config_to_value);
    let field_ids = match body.field_ids.as_ref() {
        Some(ids) => Some(serde_json::to_value(ids)?),
        None => None,
    };

    let row = Webhooks::new(db)
        .create(CreateWebhook {
            name: body.name,
            url: body.url,
            event_pattern: body.event_pattern,
            enabled: body.enabled,
            headers,
            retry_config,
            field_ids,
        })
        .await?;
    audit(
        &pool,
        actor.map(|Extension(a)| a),
        "webhook.created",
        row.id.to_string(),
        Some(to_resource(&row)),
    )
    .await;
    Ok(Document::new(to_resource(&row)).into_response_with(StatusCode::CREATED))
}

pub(crate) async fn update(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateWebhookInput>,
) -> Result<impl IntoResponse, Error> {
    let headers = match body.headers {
        Some(Some(h)) => Some(Some(serde_json::to_value(&h)?)),
        Some(None) => Some(None),
        None => None,
    };
    let retry_config = body
        .retry_config
        .map(|opt| opt.as_ref().map(retry_config_to_value));
    let field_ids = match body.field_ids {
        Some(Some(ids)) => Some(Some(serde_json::to_value(&ids)?)),
        Some(None) => Some(None),
        None => None,
    };

    let row = Webhooks::new(db)
        .update(
            id,
            UpdateWebhook {
                url: body.url,
                event_pattern: body.event_pattern,
                enabled: body.enabled,
                headers,
                retry_config,
                field_ids,
            },
        )
        .await?
        .ok_or(Error::NotFound)?;
    audit(
        &pool,
        actor.map(|Extension(a)| a),
        "webhook.updated",
        row.id.to_string(),
        Some(to_resource(&row)),
    )
    .await;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn destroy(
    State(db): State<Arc<dyn Database>>,
    State(pool): State<Pool>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Error> {
    if Webhooks::new(db).delete(id).await? {
        audit(
            &pool,
            actor.map(|Extension(a)| a),
            "webhook.deleted",
            id.to_string(),
            None,
        )
        .await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Error::NotFound)
    }
}
