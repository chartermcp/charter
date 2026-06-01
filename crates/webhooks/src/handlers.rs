//! Admin CRUD handlers for `/webhooks`.
//!
//! Each handler extracts a [`db::Pool`] (via `State`, so the crate composes
//! into any app state that can yield one), runs the repository, and returns a
//! JSON:API document built with the shared [`validation`] helpers. Inputs are
//! parsed + validated by the [`Valid`](validation::Valid) extractor.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::Pool;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, Valid, resource};

use crate::error::Error;
use crate::inputs::{CreateWebhookInput, RetryConfigInput, UpdateWebhookInput};
use crate::repository::Webhooks;
use crate::types::{CreateWebhook, UpdateWebhook, WebhookRow};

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

pub(crate) async fn index(State(pool): State<Pool>) -> Result<impl IntoResponse, Error> {
    let rows = Webhooks::new(pool).list().await?;
    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Ok(Document::new(data))
}

pub(crate) async fn show(
    State(pool): State<Pool>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, Error> {
    let row = Webhooks::new(pool).get(id).await?.ok_or(Error::NotFound)?;
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn store(
    State(pool): State<Pool>,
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

    let row = Webhooks::new(pool)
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
    Ok(Document::new(to_resource(&row)).into_response_with(StatusCode::CREATED))
}

pub(crate) async fn update(
    State(pool): State<Pool>,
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

    let row = Webhooks::new(pool)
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
    Ok(Document::new(to_resource(&row)))
}

pub(crate) async fn destroy(
    State(pool): State<Pool>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Error> {
    if Webhooks::new(pool).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Error::NotFound)
    }
}
