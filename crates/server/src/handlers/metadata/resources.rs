//! `/v1/metadata/resources` CRUD, straight over the [`db::Resources`]
//! repository.
//!
//! Ported from the former `api` crate's registry handlers +
//! `RegistryResourceService`. The service wrapper is gone — the handler
//! extracts the request, builds the repository input, and formats the JSON:API
//! response.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateResource as DbCreate, ResourceRow, Resources, UpdateResource as DbUpdate};
use serde_json::json;
use uuid::Uuid;
use validation::Valid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::inputs::{CreateResource, UpdateResource};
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
    let rows = Resources::new(state.db()).list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, MetadataError> {
    let row = Resources::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateResource>,
) -> Result<impl IntoResponse, MetadataError> {
    let row = Resources::new(state.db())
        .create(DbCreate {
            name: body.name,
            description: body.description,
            enabled: body.enabled,
            read_only: body.read_only,
            allow_anonymous_access: body.allow_anonymous_access,
        })
        .await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateResource>,
) -> Result<Document, MetadataError> {
    let row = Resources::new(state.db())
        .update(
            id,
            DbUpdate {
                description: body.description,
                enabled: body.enabled,
                read_only: body.read_only,
                allow_anonymous_access: body.allow_anonymous_access,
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
    if Resources::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
