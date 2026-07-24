//! `/v1/metadata/fields` CRUD, straight over the [`db::Fields`] repository.
//!
//! `fields` is a child of `resources`, so each row carries a `resource`
//! relationship. The `enum_values`/`validations` jsonb translation that used to
//! live in `FieldService` is inlined into the create/update handlers.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateField, FieldRow, Fields, FieldsFilter, UpdateField};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::Valid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::inputs::{CreateFieldInput, UpdateFieldInput};
use crate::handlers::metadata::jsonapi::{
    AsResource, Collection, Created, Document, Resource, one_relationship,
};
use crate::handlers::metadata::resources::TYPE_NAME as RESOURCE_TYPE;
use crate::state::AppState;

/// JSON:API `type` for field objects.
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

/// Query string for the list endpoint: `?resource_id=` scopes to one resource.
#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, MetadataError> {
    let rows = Fields::new(state.db())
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
) -> Result<Document, MetadataError> {
    let row = Fields::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateFieldInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let enum_values = match body.enum_values {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.map(Value::Array);

    let row = Fields::new(state.db())
        .create(CreateField {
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
    Valid(body): Valid<UpdateFieldInput>,
) -> Result<Document, MetadataError> {
    let enum_values = match body.enum_values {
        Some(v) => Some(serde_json::to_value(v)?),
        None => None,
    };
    let validations = body.validations.map(Value::Array);

    let row = Fields::new(state.db())
        .update(
            id,
            UpdateField {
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
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    if Fields::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
