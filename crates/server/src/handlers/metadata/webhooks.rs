//! `/v1/metadata/webhooks` CRUD, straight over the [`db::Webhooks`] repository.
//! Event dispatch is driven separately by
//! [`ResourceService`](crate::services::resource::ResourceService).
//!
//! `secret` is never surfaced — [`AsResource`] builds the attribute map by
//! hand rather than serializing the row, so the HMAC key cannot leak out.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};
use serde_json::{Value, json};
use uuid::Uuid;
use validation::Valid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::inputs::{CreateWebhookInput, RetryConfigInput, UpdateWebhookInput};
use crate::handlers::metadata::jsonapi::{AsResource, Collection, Created, Document, Resource};
use crate::state::AppState;

/// JSON:API `type` for webhook objects.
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

/// Wire form of the retry policy — camelCase keys for the `retry_config` jsonb column.
fn retry_config_to_value(rc: &RetryConfigInput) -> Value {
    json!({
        "maxAttempts": rc.max_attempts,
        "backoffMultiplier": rc.backoff_multiplier,
        "initialDelayMs": rc.initial_delay_ms,
        "maxDelayMs": rc.max_delay_ms,
    })
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "webhooks", async {
        let rows = Webhooks::new(state.db()).list().await?;
        Ok(Collection {
            data: rows.iter().map(AsResource::as_resource).collect(),
        })
    })
    .await
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "webhooks", async {
        let row = Webhooks::new(state.db())
            .get(id)
            .await?
            .ok_or(MetadataError::NotFound)?;
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateWebhookInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "webhooks", async {
        let headers = match body.headers {
            Some(h) => Some(serde_json::to_value(h)?),
            None => None,
        };
        let retry_config = body.retry_config.as_ref().map(retry_config_to_value);
        let field_ids = match body.field_ids {
            Some(ids) => Some(serde_json::to_value(ids)?),
            None => None,
        };

        let row = Webhooks::new(state.db())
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
        Ok(Created(Document {
            data: row.as_resource(),
        }))
    })
    .await
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateWebhookInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "webhooks", async {
        // The doubled `Option` distinguishes "key absent" (leave alone) from
        // "key present but null" (clear the column).
        let headers = match body.headers {
            Some(Some(h)) => Some(Some(serde_json::to_value(h)?)),
            Some(None) => Some(None),
            None => None,
        };
        let retry_config = body
            .retry_config
            .map(|opt| opt.as_ref().map(retry_config_to_value));
        let field_ids = match body.field_ids {
            Some(Some(ids)) => Some(Some(serde_json::to_value(ids)?)),
            Some(None) => Some(None),
            None => None,
        };

        let row = Webhooks::new(state.db())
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
            .ok_or(MetadataError::NotFound)?;
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "webhooks", async {
        if Webhooks::new(state.db()).delete(id).await? {
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(MetadataError::NotFound)
        }
    })
    .await
}
