//! Shared state for the docs router.

use std::sync::Arc;

use db::Database;

/// Router state: the shared connection pool plus the Charter application
/// version (the `charter` crate version, passed in by the composition root).
/// Handlers load the registry rows per request and regenerate the spec, so the
/// docs always reflect the live schema (same freshness tradeoff as
/// `/openapi.json`).
#[derive(Clone)]
pub(crate) struct DocsState {
    pub db: Arc<dyn Database>,
    /// Displayed in the header.
    pub display_name: String,
    /// Displayed in the header. Sourced from the binary's `CARGO_PKG_VERSION`
    /// rather than the spec's `info.version` (which is the `openapi` crate's
    /// own version).
    pub version: &'static str,
}
