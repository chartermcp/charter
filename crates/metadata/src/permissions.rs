use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreatePermission, UpdatePermission};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource, one_relationship};
use crate::resources::TYPE_NAME as RESOURCE_TYPE;

pub const TYPE_NAME: &str = "permissions";

#[derive(Debug, FromRow)]
pub struct PermissionRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub role: String,
    pub action: String,
    pub fields: Value,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AsResource for PermissionRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "role": self.role,
                "action": self.action,
                "fields": self.fields,
                "filters": self.filters,
                "checks": self.checks,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: Some(one_relationship("resource", RESOURCE_TYPE, self.resource_id)),
        }
    }
}

macro_rules! columns {
    () => {
        "id, resource_id, role, action, fields, filters, checks, created_at, updated_at"
    };
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    resource_id: Option<Uuid>,
    role: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows: Vec<PermissionRow> = match (q.resource_id, q.role.as_deref()) {
        (Some(rid), Some(role)) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_permissions
                 WHERE resource_id = $1 AND role = $2
                 ORDER BY action"
            ))
            .bind(rid)
            .bind(role)
            .fetch_all(&state.pool)
            .await?
        }
        (Some(rid), None) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_permissions WHERE resource_id = $1 ORDER BY role, action"
            ))
            .bind(rid)
            .fetch_all(&state.pool)
            .await?
        }
        (None, Some(role)) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_permissions WHERE role = $1 ORDER BY resource_id, action"
            ))
            .bind(role)
            .fetch_all(&state.pool)
            .await?
        }
        (None, None) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_permissions ORDER BY resource_id, role, action"
            ))
            .fetch_all(&state.pool)
            .await?
        }
    };
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row: Option<PermissionRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_permissions WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreatePermission>,
) -> Result<impl IntoResponse, ApiError> {
    let parent_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sn_resources WHERE id = $1)",
    )
    .bind(body.resource_id)
    .fetch_one(&state.pool)
    .await?;
    if !parent_exists {
        return Err(ApiError::BadRequest(format!(
            "resource_id `{}` does not exist",
            body.resource_id
        )));
    }

    let fields = serde_json::to_value(&body.fields)?;
    let filters = body.filters.as_ref().map(|v| Value::Array(v.clone()));
    let checks = body.checks.as_ref().map(|v| Value::Array(v.clone()));

    let row: PermissionRow = sqlx::query_as(concat!(
        "INSERT INTO sn_permissions (resource_id, role, action, fields, filters, checks)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING ",
        columns!()
    ))
    .bind(body.resource_id)
    .bind(&body.role)
    .bind(&body.action)
    .bind(&fields)
    .bind(&filters)
    .bind(&checks)
    .fetch_one(&state.pool)
    .await?;
    Ok(Created(Document { data: row.as_resource() }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdatePermission>,
) -> Result<Document, ApiError> {
    let fields_value = match body.fields.as_ref() {
        Some(f) => Some(serde_json::to_value(f)?),
        None => None,
    };
    let filters_set = body.filters.is_some();
    let filters_value = body.filters.unwrap_or(None).map(Value::Array);
    let checks_set = body.checks.is_some();
    let checks_value = body.checks.unwrap_or(None).map(Value::Array);

    let row: Option<PermissionRow> = sqlx::query_as(concat!(
        "UPDATE sn_permissions SET
            role       = COALESCE($2, role),
            action     = COALESCE($3, action),
            fields     = COALESCE($4, fields),
            filters    = CASE WHEN $5 THEN $6 ELSE filters END,
            checks     = CASE WHEN $7 THEN $8 ELSE checks END,
            updated_at = now()
         WHERE id = $1
         RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(&body.role)
    .bind(&body.action)
    .bind(&fields_value)
    .bind(filters_set).bind(&filters_value)
    .bind(checks_set).bind(&checks_value)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM sn_permissions WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
