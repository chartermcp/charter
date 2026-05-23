use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateWebhook, UpdateWebhook};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource};

pub const TYPE_NAME: &str = "webhooks";

#[derive(Debug, FromRow)]
pub struct WebhookRow {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: bool,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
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

macro_rules! columns {
    () => {
        "id, name, url, event_pattern, enabled, headers, retry_config, \
         field_ids, created_at, updated_at"
    };
}

pub async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows: Vec<WebhookRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_webhooks ORDER BY name"
    ))
    .fetch_all(&state.pool)
    .await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row: Option<WebhookRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_webhooks WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateWebhook>,
) -> Result<impl IntoResponse, ApiError> {
    let headers = match body.headers.as_ref() {
        Some(h) => Some(serde_json::to_value(h)?),
        None => None,
    };
    let retry_config = body.retry_config.as_ref().map(|r| {
        json!({
            "maxAttempts": r.max_attempts,
            "backoffMultiplier": r.backoff_multiplier,
            "initialDelayMs": r.initial_delay_ms,
            "maxDelayMs": r.max_delay_ms,
        })
    });
    let field_ids = match body.field_ids.as_ref() {
        Some(ids) => Some(serde_json::to_value(ids)?),
        None => None,
    };

    let row: WebhookRow = sqlx::query_as(concat!(
        "INSERT INTO sn_webhooks
            (name, url, event_pattern, enabled, headers, retry_config, field_ids)
         VALUES ($1, $2, $3, COALESCE($4, true), $5, $6, $7)
         RETURNING ",
        columns!()
    ))
    .bind(&body.name)
    .bind(&body.url)
    .bind(&body.event_pattern)
    .bind(body.enabled)
    .bind(&headers)
    .bind(&retry_config)
    .bind(&field_ids)
    .fetch_one(&state.pool)
    .await?;
    Ok(Created(Document { data: row.as_resource() }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateWebhook>,
) -> Result<Document, ApiError> {
    let headers_set = body.headers.is_some();
    let headers_value = match body.headers.unwrap_or(None) {
        Some(h) => Some(serde_json::to_value(h)?),
        None => None,
    };
    let retry_set = body.retry_config.is_some();
    let retry_value = body.retry_config.unwrap_or(None).map(|r| {
        json!({
            "maxAttempts": r.max_attempts,
            "backoffMultiplier": r.backoff_multiplier,
            "initialDelayMs": r.initial_delay_ms,
            "maxDelayMs": r.max_delay_ms,
        })
    });
    let field_ids_set = body.field_ids.is_some();
    let field_ids_value = match body.field_ids.unwrap_or(None) {
        Some(ids) => Some(serde_json::to_value(&ids)?),
        None => None,
    };

    let row: Option<WebhookRow> = sqlx::query_as(concat!(
        "UPDATE sn_webhooks SET
            url           = COALESCE($2, url),
            event_pattern = COALESCE($3, event_pattern),
            enabled       = COALESCE($4, enabled),
            headers       = CASE WHEN $5 THEN $6 ELSE headers END,
            retry_config  = CASE WHEN $7 THEN $8 ELSE retry_config END,
            field_ids     = CASE WHEN $9 THEN $10 ELSE field_ids END,
            updated_at    = now()
         WHERE id = $1
         RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(&body.url)
    .bind(&body.event_pattern)
    .bind(body.enabled)
    .bind(headers_set).bind(&headers_value)
    .bind(retry_set).bind(&retry_value)
    .bind(field_ids_set).bind(&field_ids_value)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM sn_webhooks WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
