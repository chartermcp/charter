//! Per-request data loading.
//!
//! The only DB-touching module: lists the same registry rows the
//! `/openapi.json`/`/openapi.yaml` handler
//! (`crates/server/src/handlers/openapi.rs`) loads, and regenerates the spec
//! via `openapi::build_spec`. Everything downstream is pure.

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

/// Load the registry and build the spec. The docs site always includes the
/// admin `/v1/metadata/*` registry routes (`include_registry = true`) so it can
/// render the Metadata section; the public `/openapi.json` keeps those gated
/// behind `?registry=true`.
pub(crate) async fn load(db: &Arc<dyn Database>) -> Result<Loaded, DocsError> {
    let resources = Resources::new(Arc::clone(db)).list().await?;
    let fields = Fields::new(Arc::clone(db))
        .list(FieldsFilter::default())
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
