//! `/registry/resources` CRUD, over the [`database::registry::Resources`]
//! validate-then-persist wrapper. Validation and repository-input
//! construction live in `crates/registry`, shared with the MCP tool surface
//! and the config importer.

use crate::http::Parsed;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use database::db::ResourceRow;
use kernel::types::{CreateResourceInput, UpdateResourceInput};
use serde_json::json;
use uuid::Uuid;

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
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "resources", async {
        let rows = database::registry::Resources::new(state.db()).list().await?;
        Ok(Collection {
            data: rows.iter().map(AsResource::as_resource).collect(),
        })
    })
    .await
}

pub(crate) async fn get(State(state): State<AppState>, Path(id): Path<Uuid>) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "resources", async {
        let row = database::registry::Resources::new(state.db())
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
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Parsed(body): Parsed<CreateResourceInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "resources", async {
        let resources =
            database::registry::Resources::new(state.db()).with_activity(crate::audit::http(&state, &actor));
        let row = database::registry::create_resource(&resources, body).await?;
        // Guards the delete-then-recreate-within-TTL race, where a stale
        // entry may sit under the old resource's UUID key, not the name.
        state.resource_cache().invalidate_all();
        Ok(Created(Document {
            data: row.as_resource(),
        }))
    })
    .await
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
    Parsed(body): Parsed<UpdateResourceInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "resources", async {
        let resources =
            database::registry::Resources::new(state.db()).with_activity(crate::audit::http(&state, &actor));
        let row = database::registry::update_resource(&resources, id, body)
            .await?
            .ok_or(MetadataError::NotFound)?;
        // `Resources::find` resolves UUID-or-name, so a name-keyed eviction
        // could miss an entry cached under its id — wipe the whole cache.
        state.resource_cache().invalidate_all();
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "resources", async {
        if database::registry::Resources::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .delete(id)
            .await?
        {
            // Only the id is in hand — resolving it to a name would need an
            // extra lookup, so wipe the whole cache instead.
            state.resource_cache().invalidate_all();
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(MetadataError::NotFound)
        }
    })
    .await
}
