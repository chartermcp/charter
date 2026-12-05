//! `/registry/resources/{resource}/fields[/{field}]` CRUD, over the
//! [`database::registry::ResourceFields`] validate-then-persist wrapper.
//!
//! A binding carries the per-resource rules (`required`, `sortable`, …)
//! layered onto a shared field definition, so each row relates to both its
//! `resource` and its `field`.

use crate::http::Parsed;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use database::db::ResourceField;
use kernel::types::{AttachFieldInput, UpdateResourceFieldInput};
use serde_json::json;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::fields::TYPE_NAME as FIELD_TYPE;
use crate::handlers::metadata::jsonapi::{AsResource, Collection, Created, Document, Resource, relationships};
use crate::handlers::metadata::resources::TYPE_NAME as RESOURCE_TYPE;
use crate::state::AppState;

/// JSON:API `type` for resource↔field binding objects.
pub(crate) const TYPE_NAME: &str = "resource-fields";

impl AsResource for ResourceField {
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
            relationships: Some(relationships(&[
                ("resource", RESOURCE_TYPE, self.resource_id),
                ("field", FIELD_TYPE, self.field_id),
            ])),
        }
    }
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Path(resource): Path<String>,
) -> Result<Collection, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "resource_fields", async {
        let rows = database::registry::ResourceFields::new(state.db())
            .list(&resource)
            .await?
            .ok_or(MetadataError::NotFound)?;
        Ok(Collection {
            data: rows.iter().map(AsResource::as_resource).collect(),
        })
    })
    .await
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path((resource, field)): Path<(String, String)>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "resource_fields", async {
        let row = database::registry::ResourceFields::new(state.db())
            .get(&resource, &field)
            .await?
            .ok_or(MetadataError::NotFound)?;
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn attach(
    State(state): State<AppState>,
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Path(resource): Path<String>,
    Parsed(body): Parsed<AttachFieldInput>,
) -> Result<impl IntoResponse, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "resource_fields", async {
        let row = database::registry::ResourceFields::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .attach(&resource, body)
            .await?;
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
    Path((resource, field)): Path<(String, String)>,
    Parsed(body): Parsed<UpdateResourceFieldInput>,
) -> Result<Document, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update", "resource_fields", async {
        let row = database::registry::ResourceFields::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .update(&resource, &field, body)
            .await?
            .ok_or(MetadataError::NotFound)?;
        state.resource_cache().invalidate_all();
        Ok(Document {
            data: row.as_resource(),
        })
    })
    .await
}

pub(crate) async fn detach(
    State(state): State<AppState>,
    Extension(actor): Extension<database::ledger::AuditSubject>,
    Path((resource, field)): Path<(String, String)>,
) -> Result<StatusCode, MetadataError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "resource_fields", async {
        if database::registry::ResourceFields::new(state.db())
            .with_activity(crate::audit::http(&state, &actor))
            .detach(&resource, &field)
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
