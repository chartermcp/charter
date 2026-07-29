//! `/v1/metadata/permissions` CRUD, over the [`registry::Permissions`]
//! validate-then-persist wrapper.
//!
//! Like `fields`, a permission is a child of a resource and carries a
//! `resource` relationship. The `fields`/`filters`/`checks` jsonb translation
//! that used to live in `PermissionService`, then inline in the handlers,
//! now lives in `crates/registry` (see its module doc) so the MCP tool
//! surface and the config importer share the same shaping and validation.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{PermissionRow, PermissionsFilter};
use serde::Deserialize;
use serde_json::json;
use types::{CreatePermissionInput, UpdatePermissionInput};
use uuid::Uuid;
use validation::Parsed;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::jsonapi::{
    AsResource, Collection, Created, Document, Resource, one_relationship,
};
use crate::handlers::metadata::resources::TYPE_NAME as RESOURCE_TYPE;
use crate::state::AppState;

/// JSON:API `type` for permission objects.
pub(crate) const TYPE_NAME: &str = "permissions";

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
            relationships: Some(one_relationship(
                "resource",
                RESOURCE_TYPE,
                self.resource_id,
            )),
        }
    }
}

/// Query string for the list endpoint: `?resource_id=&role=`.
#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
    role: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, MetadataError> {
    let rows = registry::Permissions::new(state.db())
        .list(PermissionsFilter {
            resource_id: q.resource_id,
            role: q.role,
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
    let row = registry::Permissions::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Parsed(body): Parsed<CreatePermissionInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let row = registry::Permissions::new(state.db()).create(body).await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Parsed(body): Parsed<UpdatePermissionInput>,
) -> Result<Document, MetadataError> {
    let row = registry::Permissions::new(state.db())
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
    if registry::Permissions::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
