//! `/registry/fields` CRUD, over the [`database::registry::Fields`]
//! validate-then-persist wrapper.
//!
//! Fields are reusable definitions with no resource of their own; the
//! per-resource rules and the `resource`/`field` relationships live on the
//! binding, see `handlers::metadata::resource_fields`.

use crate::http::Parsed;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use database::db::FieldRow;
use kernel::types::{CreateFieldInput, UpdateFieldInput};
use serde_json::json;
use uuid::Uuid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::jsonapi::{AsResource, Collection, Created, Document, Resource};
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
                "display_name": self.display_name,
                "description": self.description,
                "content_type": self.content_type,
                "enum_values": self.enum_values,
                "relations": self.relations,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "fields", async {
        let rows = database::registry::Fields::new(state.db()).list().await?;
        Ok(Collection {
            data: rows.iter().map(AsResource::as_resource).collect(),
        })
    })
    .await
}

pub(crate) async fn get(State(state): State<AppState>, Path(id): Path<Uuid>) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "fields", async {
        let row = database::registry::Fields::new(state.db())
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
    Parsed(body): Parsed<CreateFieldInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "fields", async {
        let row = database::registry::Fields::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .create(body)
            .await?;
        // A fresh definition isn't bound to any resource yet, so nothing in
        // the cache can be stale — invalidated anyway since mutations here
        // are rare and this keeps the three handlers symmetric.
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
    Parsed(body): Parsed<UpdateFieldInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "fields", async {
        let row = database::registry::Fields::new(state.db())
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
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "fields", async {
        if database::registry::Fields::new(state.db())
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
