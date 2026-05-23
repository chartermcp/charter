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
use crate::inputs::{CreateField, UpdateField};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource, one_relationship};
use crate::resources::TYPE_NAME as RESOURCE_TYPE;

pub const TYPE_NAME: &str = "fields";

#[derive(Debug, FromRow)]
pub struct FieldRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub name: String,
    pub field_type: String,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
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

impl AsResource for FieldRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "name": self.name,
                "type": self.field_type,
                "required": self.required,
                "sortable": self.sortable,
                "searchable": self.searchable,
                "unique": self.is_unique,
                "display_name": self.display_name,
                "description": self.description,
                "content_type": self.content_type,
                "default_value": self.default_value,
                "enum_values": self.enum_values,
                "validations": self.validations,
                "generated_from": self.generated_from,
                "relations": self.relations,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: Some(one_relationship("resource", RESOURCE_TYPE, self.resource_id)),
        }
    }
}

macro_rules! columns {
    () => {
        "id, resource_id, name, field_type, required, sortable, searchable, \
         is_unique, display_name, description, content_type, default_value, \
         enum_values, validations, generated_from, relations, created_at, updated_at"
    };
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    resource_id: Option<Uuid>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows: Vec<FieldRow> = match q.resource_id {
        Some(rid) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_fields WHERE resource_id = $1 ORDER BY name"
            ))
            .bind(rid)
            .fetch_all(&state.pool)
            .await?
        }
        None => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM sn_fields ORDER BY resource_id, name"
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
    let row: Option<FieldRow> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sn_fields WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateField>,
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

    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row: FieldRow = sqlx::query_as(concat!(
        "INSERT INTO sn_fields
            (resource_id, name, field_type, required, sortable, searchable, is_unique,
             display_name, description, content_type, default_value, enum_values,
             validations, generated_from, relations)
         VALUES ($1, $2, $3, COALESCE($4, false), COALESCE($5, false), COALESCE($6, false),
                 COALESCE($7, false), $8, $9, $10, $11, $12, $13, $14, $15)
         RETURNING ",
        columns!()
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
    Ok(Created(Document { data: row.as_resource() }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateField>,
) -> Result<Document, ApiError> {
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

    let row: Option<FieldRow> = sqlx::query_as(concat!(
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
         RETURNING ",
        columns!()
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
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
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
