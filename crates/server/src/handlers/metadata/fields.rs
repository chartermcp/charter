//! `/v1/metadata/fields` CRUD, over the [`registry::Fields`]
//! validate-then-persist wrapper.
//!
//! `fields` is a child of `resources`, so each row carries a `resource`
//! relationship. The `enum_values`/`validations` jsonb translation that used
//! to live in `FieldService`, then inline in the create/update handlers,
//! now lives in `crates/registry` (see its module doc) so the MCP tool
//! surface and the config importer share the same shaping and validation.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{FieldRow, FieldsFilter};
use serde::Deserialize;
use serde_json::json;
use types::{CreateFieldInput, UpdateFieldInput};
use uuid::Uuid;
use validation::Parsed;

use crate::handlers::metadata::error::MetadataError;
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
    let rows = registry::Fields::new(state.db())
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
    let row = registry::Fields::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Parsed(body): Parsed<CreateFieldInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let row = registry::Fields::new(state.db()).create(body).await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Parsed(body): Parsed<UpdateFieldInput>,
) -> Result<Document, MetadataError> {
    let row = registry::Fields::new(state.db())
        .update(id, body)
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
    if registry::Fields::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
