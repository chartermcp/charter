//! Per-request data loading.
//!
//! The only DB-touching module: lists the same registry rows the openapi
//! endpoint loads (`crates/api/src/handlers/openapi.rs`) and regenerates the
//! spec via `openapi::build_spec`. Everything downstream is pure.

use std::sync::Arc;

use db::{
    Database, FieldRow, Fields, FieldsFilter, Permissions, PermissionsFilter, ResourceRow,
    Resources,
};
use serde_json::Value;

use crate::error::DocsError;

/// The generated spec plus the typed rows used to enrich rendering (declared
/// field order, `display_name`, resource descriptions).
pub(crate) struct Loaded {
    pub spec: Value,
    pub resources: Vec<ResourceRow>,
    pub fields: Vec<FieldRow>,
}

/// Load the registry and build the public spec (registry routes excluded).
pub(crate) async fn load(db: &Arc<dyn Database>) -> Result<Loaded, DocsError> {
    let resources = Resources::new(Arc::clone(db)).list().await?;
    let fields = Fields::new(Arc::clone(db))
        .list(FieldsFilter::default())
        .await?;
    let permissions = Permissions::new(Arc::clone(db))
        .list(PermissionsFilter::default())
        .await?;
    let spec = openapi::build_spec(&resources, &fields, &permissions, false);
    Ok(Loaded {
        spec,
        resources,
        fields,
    })
}
