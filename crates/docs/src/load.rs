//! Per-request data loading.
//!
//! The only DB-touching module: lists the same registry rows the
//! `/openapi.json`/`/openapi.yaml` handler
//! (`crates/server/src/handlers/openapi.rs`) loads, and regenerates the spec
//! via `openapi::build_spec`. Everything downstream is pure.

use std::sync::Arc;

use kernel::db::{
    Database, Permissions, PermissionsFilter, ResourceField, ResourceFields, ResourceFieldsFilter, ResourceRow,
    Resources,
};
use serde_json::Value;

use crate::error::DocsError;

/// The generated spec plus the typed rows used to enrich rendering (declared
/// field order, `display_name`, resource descriptions).
pub(crate) struct Loaded {
    pub spec: Value,
    pub resources: Vec<ResourceRow>,
    pub fields: Vec<ResourceField>,
}

/// Load the registry and build the spec, always with the admin
/// `/registry/*` registry routes included (`include_registry = true`) so
/// docs can render the Metadata section — unlike the public `/openapi.json`.
pub(crate) async fn load(db: &Arc<dyn Database>) -> Result<Loaded, DocsError> {
    let resources = Resources::new(Arc::clone(db)).list().await?;
    let fields = ResourceFields::new(Arc::clone(db))
        .list(ResourceFieldsFilter { resource_id: None })
        .await?;
    let permissions = Permissions::new(Arc::clone(db))
        .list(PermissionsFilter::default())
        .await?;
    let spec = openapi::build_spec(&resources, &fields, &permissions, true);
    Ok(Loaded {
        spec,
        resources,
        fields,
    })
}
