use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::FromRow;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateResource, UpdateResource};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource};

pub const TYPE_NAME: &str = "resources";

#[derive(Debug, FromRow)]
pub struct ResourceRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub enable_soft_delete: bool,
    pub allow_anonymous_access: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AsResource for ResourceRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "name": self.name,
                "description": self.description,
                "enabled": self.enabled,
                "read_only": self.read_only,
                "enable_soft_delete": self.enable_soft_delete,
                "allow_anonymous_access": self.allow_anonymous_access,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

macro_rules! columns {
    () => {
        "id, name, description, enabled, read_only, enable_soft_delete, \
         allow_anonymous_access, created_at, updated_at"
    };
}

pub async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows: Vec<ResourceRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_resources ORDER BY name"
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
    let row: Option<ResourceRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_resources WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateResource>,
) -> Result<impl IntoResponse, ApiError> {
    let row: ResourceRow = sqlx::query_as(concat!(
        "INSERT INTO sn_resources
            (name, description, enabled, read_only, enable_soft_delete, allow_anonymous_access)
         VALUES ($1, $2, COALESCE($3, true), COALESCE($4, false), COALESCE($5, false), COALESCE($6, false))
         RETURNING ",
        columns!()
    ))
    .bind(&body.name)
    .bind(&body.description)
    .bind(body.enabled)
    .bind(body.read_only)
    .bind(body.enable_soft_delete)
    .bind(body.allow_anonymous_access)
    .fetch_one(&state.pool)
    .await?;
    Ok(Created(Document { data: row.as_resource() }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateResource>,
) -> Result<Document, ApiError> {
    let description_set = body.description.is_some();
    let description_value = body.description.unwrap_or(None);

    let row: Option<ResourceRow> = sqlx::query_as(concat!(
        "UPDATE sn_resources SET
            description            = CASE WHEN $2 THEN $3 ELSE description END,
            enabled                = COALESCE($4, enabled),
            read_only              = COALESCE($5, read_only),
            enable_soft_delete     = COALESCE($6, enable_soft_delete),
            allow_anonymous_access = COALESCE($7, allow_anonymous_access),
            updated_at             = now()
         WHERE id = $1
         RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(description_set)
    .bind(description_value)
    .bind(body.enabled)
    .bind(body.read_only)
    .bind(body.enable_soft_delete)
    .bind(body.allow_anonymous_access)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM sn_resources WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
