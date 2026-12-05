//! Shared state for the docs router.

use std::sync::Arc;

use database::db::Database;

/// Router state: the shared connection pool plus the Charter application
/// version. Handlers load the registry rows per request and regenerate the
/// spec, so the docs always reflect the live schema.
#[derive(Clone)]
pub(crate) struct DocsState {
    pub db: Arc<dyn Database>,
    /// Displayed in the header.
    pub display_name: String,
    /// Displayed in the header; the binary's `CARGO_PKG_VERSION`, not the
    /// spec's own `info.version`.
    pub version: &'static str,
}
