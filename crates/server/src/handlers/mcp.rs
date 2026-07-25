use axum::Router;

use crate::AppState;

/// Build the MCP server router.
pub(crate) fn router(state: &AppState) -> Router {
    mcp_server::router(state.db())
}

// Checks if the MCP server is disabled from the environment variable.
#[must_use]
pub(crate) fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_MCP_SERVER").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
