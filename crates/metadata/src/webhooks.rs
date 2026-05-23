use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateWebhook as DbCreate, UpdateWebhook as DbUpdate, WebhookRow, Webhooks};
use serde_json::json;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateWebhook, RetryConfigInput, UpdateWebhook};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource};

pub(crate) const TYPE_NAME: &str = "webhooks";

impl AsResource for WebhookRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "name": self.name,
                "url": self.url,
                "event_pattern": self.event_pattern,
                "enabled": self.enabled,
                "headers": self.headers,
                "retry_config": self.retry_config,
                "field_ids": self.field_ids,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

fn retry_config_to_value(rc: &RetryConfigInput) -> serde_json::Value {
    json!({
        "maxAttempts": rc.max_attempts,
        "backoffMultiplier": rc.backoff_multiplier,
        "initialDelayMs": rc.initial_delay_ms,
        "maxDelayMs": rc.max_delay_ms,
    })
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows = Webhooks::new(state.pool.clone()).list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = Webhooks::new(state.pool.clone()).get(id).await?;
    row.map(|r| Document {
        data: r.as_resource(),
    })
    .ok_or(ApiError::NotFound)
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateWebhook>,
) -> Result<impl IntoResponse, ApiError> {
    let headers = match body.headers.as_ref() {
        Some(h) => Some(serde_json::to_value(h)?),
        None => None,
    };
    let retry_config = body.retry_config.as_ref().map(retry_config_to_value);
    let field_ids = match body.field_ids.as_ref() {
        Some(ids) => Some(serde_json::to_value(ids)?),
        None => None,
    };

    let row = Webhooks::new(state.pool.clone())
        .create(DbCreate {
            name: body.name,
            url: body.url,
            event_pattern: body.event_pattern,
            enabled: body.enabled,
            headers,
            retry_config,
            field_ids,
        })
        .await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateWebhook>,
) -> Result<Document, ApiError> {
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

    let row = Webhooks::new(state.pool.clone())
        .update(
            id,
            DbUpdate {
                url: body.url,
                event_pattern: body.event_pattern,
                enabled: body.enabled,
                headers,
                retry_config,
                field_ids,
            },
        )
        .await?;
    row.map(|r| Document {
        data: r.as_resource(),
    })
    .ok_or(ApiError::NotFound)
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if Webhooks::new(state.pool.clone()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
