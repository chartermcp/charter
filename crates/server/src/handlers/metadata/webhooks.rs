//! `/registry/webhooks` CRUD, straight over the [`kernel::db::Webhooks`] repository.
//! Event dispatch is driven separately by
//! [`ResourceService`](kernel::v1::ResourceService::ResourceService).
//!
//! `secret` is never surfaced — [`AsResource`] builds the attribute map by
//! hand rather than serializing the row, so the HMAC key cannot leak out.

use crate::http::Valid;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kernel::db::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};
use kernel::types::Patch;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::inputs::{CreateWebhookInput, RetryConfigInput, UpdateWebhookInput};
use crate::handlers::metadata::jsonapi::{AsResource, Collection, Created, Document, Resource};
use crate::state::AppState;

/// JSON:API `type` for webhook objects.
pub(crate) const TYPE_NAME: &str = "webhooks";

/// Reject a webhook URL that's obviously internal/loopback before it's ever
/// stored — `http_url` validation only checks the scheme, so this is the
/// create/update-time half of the SSRF guard (the other half runs at
/// delivery time in [`crate::jobs::ssrf::assert_public_url`]).
fn reject_internal_url(url: &str) -> Result<(), MetadataError> {
    if crate::jobs::ssrf::is_obviously_internal_host(url) {
        return Err(MetadataError::Validation(
            kernel::validation::ValidationErrors {
                errors: vec![kernel::validation::FieldError {
                    field: "url".to_owned(),
                    code: "invalid_url",
                    message: "webhook url must not target an internal or loopback address"
                        .to_owned(),
                }],
            },
        ));
    }
    Ok(())
}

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
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Valid(body): Valid<CreateWebhookInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "webhooks", async {
        reject_internal_url(&body.url)?;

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
        record_webhook(&state, &actor, "webhook.created", "after", &row).await;
        Ok(Created(Document {
            data: row.as_resource(),
        }))
    })
    .await
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateWebhookInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "webhooks", async {
        if let Some(url) = body.url.as_deref() {
            reject_internal_url(url)?;
        }

        let headers = match body.headers {
            Patch::Set(h) => Patch::Set(serde_json::to_value(h)?),
            Patch::Clear => Patch::Clear,
            Patch::Unchanged => Patch::Unchanged,
        };
        let retry_config = body.retry_config.map(|rc| retry_config_to_value(&rc));
        let field_ids = match body.field_ids {
            Patch::Set(ids) => Patch::Set(serde_json::to_value(ids)?),
            Patch::Clear => Patch::Clear,
            Patch::Unchanged => Patch::Unchanged,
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
        record_webhook(&state, &actor, "webhook.updated", "after", &row).await;
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "webhooks", async {
        let webhooks = Webhooks::new(state.db());
        let existing = webhooks.get(id).await?;
        if webhooks.delete(id).await? {
            if let Some(row) = existing {
                record_webhook(&state, &actor, "webhook.deleted", "before", &row).await;
            }
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(MetadataError::NotFound)
        }
    })
    .await
}

/// Name, url, and enabled flag only. Headers and the signing secret stay off
/// the ledger.
async fn record_webhook(
    state: &AppState,
    actor: &kernel::ledger::AuditSubject,
    action: &str,
    side: &str,
    row: &WebhookRow,
) {
    let body = json!({
        "id": row.id,
        "name": row.name,
        "url": row.url,
        "eventPattern": row.event_pattern,
        "enabled": row.enabled,
    });
    let mut data = serde_json::Map::new();
    data.insert(side.to_owned(), body);
    crate::audit::http(state, actor)
        .record(
            action,
            kernel::ledger::Entity {
                kind: "webhook".to_owned(),
                id: row.id.to_string(),
                label: Some(row.name.clone()),
            },
            Value::Object(data),
        )
        .await;
}
