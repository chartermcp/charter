//! `/v1/metadata/resources` CRUD, over the [`registry::Resources`]
//! validate-then-persist wrapper.
//!
//! Ported from the former `api` crate's registry handlers +
//! `RegistryResourceService`. The service wrapper is gone, but validation
//! and repository-input construction didn't move into this handler — they
//! live in `crates/registry` now (see its module doc), shared with the MCP
//! tool surface and the config importer. The handler just extracts the
//! request body, hands it to `registry::Resources`, and formats the
//! JSON:API response.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::ResourceRow;
use serde_json::json;
use types::{CreateResourceInput, UpdateResourceInput};
use uuid::Uuid;
use validation::Parsed;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::jsonapi::{AsResource, Collection, Created, Document, Resource};
use crate::state::AppState;

/// JSON:API `type` for resource objects.
pub(crate) const TYPE_NAME: &str = "resources";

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
                "allow_anonymous_access": self.allow_anonymous_access,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, MetadataError> {
    let rows = registry::Resources::new(state.db()).list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, MetadataError> {
    let row = registry::Resources::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Parsed(body): Parsed<CreateResourceInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let row = registry::Resources::new(state.db()).create(body).await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Parsed(body): Parsed<UpdateResourceInput>,
) -> Result<Document, MetadataError> {
    let row = registry::Resources::new(state.db())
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
    if registry::Resources::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
