use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateField, UpdateField};

#[derive(Debug, Serialize, FromRow)]
pub struct FieldRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub name: String,
    #[sqlx(rename = "field_type")]
    pub field_type: String,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    #[sqlx(rename = "is_unique")]
    pub is_unique: bool,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLUMNS: &str = "id, resource_id, name, field_type, required, sortable, searchable, \
                       is_unique, display_name, description, content_type, default_value, \
                       enum_values, validations, generated_from, relations, created_at, updated_at";

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    resource_id: Option<Uuid>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<FieldRow>>, ApiError> {
    let rows: Vec<FieldRow> = match q.resource_id {
        Some(rid) => {
            sqlx::query_as(&format!(
                "SELECT {COLUMNS} FROM sn_fields WHERE resource_id = $1 ORDER BY name"
            ))
            .bind(rid)
            .fetch_all(&state.pool)
            .await?
        }
        None => {
            sqlx::query_as(&format!(
                "SELECT {COLUMNS} FROM sn_fields ORDER BY resource_id, name"
            ))
            .fetch_all(&state.pool)
            .await?
        }
    };
    Ok(Json(rows))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<FieldRow>, ApiError> {
    let row: Option<FieldRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM sn_fields WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    row.map(Json).ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateField>,
) -> Result<impl IntoResponse, ApiError> {
    // Verify the parent resource exists; without this the FK violation only
    // surfaces as a generic 400 from the DB layer.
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

    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row: FieldRow = sqlx::query_as(&format!(
        "INSERT INTO sn_fields
            (resource_id, name, field_type, required, sortable, searchable, is_unique,
             display_name, description, content_type, default_value, enum_values,
             validations, generated_from, relations)
         VALUES ($1, $2, $3, COALESCE($4, false), COALESCE($5, false), COALESCE($6, false),
                 COALESCE($7, false), $8, $9, $10, $11, $12, $13, $14, $15)
         RETURNING {COLUMNS}"
    ))
    .bind(body.resource_id)
    .bind(&body.name)
    .bind(&body.field_type)
    .bind(body.required)
    .bind(body.sortable)
    .bind(body.searchable)
    .bind(body.unique)
    .bind(&body.display_name)
    .bind(&body.description)
    .bind(&body.content_type)
    .bind(&body.default_value)
    .bind(&enum_values)
    .bind(&validations)
    .bind(&body.generated_from)
    .bind(&body.relations)
    .fetch_one(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(row)))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateField>,
) -> Result<Json<FieldRow>, ApiError> {
    // `Option<Option<T>>` columns: outer `Some` means "the client included
    // this key"; inner `None` means "set to NULL". `CASE WHEN $present` keeps
    // the existing value when the key was omitted.
    let display_name_set = body.display_name.is_some();
    let display_name_value = body.display_name.unwrap_or(None);
    let description_set = body.description.is_some();
    let description_value = body.description.unwrap_or(None);
    let content_type_set = body.content_type.is_some();
    let content_type_value = body.content_type.unwrap_or(None);
    let generated_from_set = body.generated_from.is_some();
    let generated_from_value = body.generated_from.unwrap_or(None);
    let relations_set = body.relations.is_some();
    let relations_value = body.relations.unwrap_or(None);

    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row: Option<FieldRow> = sqlx::query_as(&format!(
        "UPDATE sn_fields SET
            field_type     = COALESCE($2, field_type),
            required       = COALESCE($3, required),
            sortable       = COALESCE($4, sortable),
            searchable     = COALESCE($5, searchable),
            is_unique      = COALESCE($6, is_unique),
            display_name   = CASE WHEN $7 THEN $8 ELSE display_name END,
            description    = CASE WHEN $9 THEN $10 ELSE description END,
            content_type   = CASE WHEN $11 THEN $12 ELSE content_type END,
            default_value  = COALESCE($13, default_value),
            enum_values    = COALESCE($14, enum_values),
            validations    = COALESCE($15, validations),
            generated_from = CASE WHEN $16 THEN $17 ELSE generated_from END,
            relations      = CASE WHEN $18 THEN $19 ELSE relations END,
            updated_at     = now()
         WHERE id = $1
         RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(&body.field_type)
    .bind(body.required)
    .bind(body.sortable)
    .bind(body.searchable)
    .bind(body.unique)
    .bind(display_name_set).bind(display_name_value)
    .bind(description_set).bind(description_value)
    .bind(content_type_set).bind(content_type_value)
    .bind(&body.default_value)
    .bind(&enum_values)
    .bind(&validations)
    .bind(generated_from_set).bind(generated_from_value)
    .bind(relations_set).bind(relations_value)
    .fetch_optional(&state.pool)
    .await?;
    row.map(Json).ok_or(ApiError::NotFound)
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM sn_fields WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
