//! Shared Topcoat context for every console page.

use std::sync::Arc;

use crate::host::{ConsoleHost, OrgFeatures};

/// What every page can reach: the server, and the names shown in the header.
pub(crate) struct ConsoleState {
    pub host: Arc<dyn ConsoleHost>,
    pub display_name: String,
    pub version: &'static str,
    pub org_features: OrgFeatures,
}
