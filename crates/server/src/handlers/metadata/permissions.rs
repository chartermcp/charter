//! `/registry/permissions` CRUD, over the [`kernel::registry::Permissions`]
//! validate-then-persist wrapper.
//!
//! Like `fields`, a permission is a child of a resource and carries a
//! `resource` relationship.

use crate::http::Parsed;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kernel::db::{PermissionRow, PermissionsFilter};
use kernel::types::{CreatePermissionInput, UpdatePermissionInput};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::jsonapi::{
    AsResource, Collection, Created, Document, Resource, one_relationship,
};
use crate::handlers::metadata::resources::TYPE_NAME as RESOURCE_TYPE;
use crate::http::query::Query;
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
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "permissions", async {
        let rows = kernel::registry::Permissions::new(state.db())
            .list(PermissionsFilter {
                resource_id: q.resource_id,
                role: q.role,
            })
            .await?;
        Ok(Collection {
            data: rows.iter().map(AsResource::as_resource).collect(),
        })
    })
    .await
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "permissions", async {
        let row = kernel::registry::Permissions::new(state.db())
            .get(id)
            .await?
            .ok_or(MetadataError::NotFound)?;
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Parsed(body): Parsed<CreatePermissionInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "permissions", async {
        let row = kernel::registry::Permissions::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .create(body)
            .await?;
        // Same rationale as `fields::create`: no cache-keying resource name
        // on the row, and mutations are rare — whole-cache wipe.
        state.resource_cache().invalidate_all();
        Ok(Created(Document {
            data: row.as_resource(),
        }))
    })
    .await
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
    Parsed(body): Parsed<UpdatePermissionInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "permissions", async {
        let row = kernel::registry::Permissions::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .update(id, body)
            .await?
            .ok_or(MetadataError::NotFound)?;
        state.resource_cache().invalidate_all();
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<kernel::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "permissions", async {
        if kernel::registry::Permissions::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .delete(id)
            .await?
        {
            state.resource_cache().invalidate_all();
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(MetadataError::NotFound)
        }
    })
    .await
}
