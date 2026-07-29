//! MCP server exposing the [`db::Database`] port as tools.
//!
//! Both transports live on [`DatabaseService`] itself — [`DatabaseService::as_stdio`]
//! for a client that spawns `charter mcp` as a child process, and
//! [`DatabaseService::to_http`] for the `/mcp` mount inside the HTTP server. They
//! are kept here rather than in the `server` or root crates so `rmcp` stays an
//! implementation detail of this one, the same way `docs::router` hides its
//! renderer.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::str_to_string,
    )
)]

mod service;

pub use service::{
    CreateFieldParams, CreateResourceParams, DatabaseService, DeleteFieldParams,
    DeletePermissionParams, DeleteResourceParams, DeleteResult, FieldOut, FilterOp, FilterParam,
    GetRecordParams, GetRecordResult, GrantPermissionParams, ListRecordsParams, ListRecordsResult,
    PermissionOut, RecordOut, RelationParam, ResourceOut, SortDirection, SortParam, ToolGroup,
    ToolInfo, UpdateFieldParams, UpdateFieldResult, UpdatePermissionParams, UpdatePermissionResult,
    UpdateResourceParams, UpdateResourceResult, ValueKind, tools,
};

/// Checks if the MCP server is disabled from the environment variable.
///
/// Mirrors `docs::disabled_from_env`: the opt-out lives with the thing it turns
/// off, so the `server` crate only has to ask.
#[must_use]
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_MCP_SERVER").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
