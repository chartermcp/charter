use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateField as DbCreate, FieldRow, Fields, FieldsFilter, UpdateField as DbUpdate};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateField, UpdateField};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource, one_relationship};
use crate::resources::TYPE_NAME as RESOURCE_TYPE;

pub(crate) const TYPE_NAME: &str = "fields";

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
            relationships: Some(one_relationship(
                "resource",
                RESOURCE_TYPE,
                self.resource_id,
            )),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows = Fields::new(state.pool.clone())
        .list(FieldsFilter {
            resource_id: q.resource_id,
        })
        .await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = Fields::new(state.pool.clone()).get(id).await?;
    row.map(|r| Document {
        data: r.as_resource(),
    })
    .ok_or(ApiError::NotFound)
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateField>,
) -> Result<impl IntoResponse, ApiError> {
    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row = Fields::new(state.pool.clone())
        .create(DbCreate {
            resource_id: body.resource_id,
            name: body.name,
            field_type: body.field_type,
            required: body.required,
            sortable: body.sortable,
            searchable: body.searchable,
            is_unique: body.unique,
            display_name: body.display_name,
            description: body.description,
            content_type: body.content_type,
            default_value: body.default_value,
            enum_values,
            validations,
            generated_from: body.generated_from,
            relations: body.relations,
        })
        .await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateField>,
) -> Result<Document, ApiError> {
    let enum_values = match body.enum_values.as_ref() {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.as_ref().map(|v| Value::Array(v.clone()));

    let row = Fields::new(state.pool.clone())
        .update(
            id,
            DbUpdate {
                field_type: body.field_type,
                required: body.required,
                sortable: body.sortable,
                searchable: body.searchable,
                is_unique: body.unique,
                display_name: body.display_name,
                description: body.description,
                content_type: body.content_type,
                default_value: body.default_value,
                enum_values,
                validations,
                generated_from: body.generated_from,
                relations: body.relations,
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
    if Fields::new(state.pool.clone()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
