//! MCP server exposing the [`kernel::db::Database`] port as tools.
//!
//! Both transports live on [`DatabaseService`] itself — [`DatabaseService::as_stdio`]
//! for a client that spawns `charter mcp` as a child process, and
//! [`DatabaseService::to_http`] for the `/mcp` mount inside the HTTP server.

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
    AttachFieldParams, CreateFieldParams, CreateResourceParams, CreateWebhookParams,
    DatabaseService, DeleteFieldParams, DeletePermissionParams, DeleteResourceParams, DeleteResult,
    DeleteWebhookParams, DetachFieldParams, FieldOut, FilterOp, FilterParam, GetRecordParams,
    GetRecordResult, GetUserParams, GetUserResult, GetWebhookParams, GetWebhookResult,
    GrantPermissionParams, ListRecordsParams, ListRecordsResult, ListResourceFieldsParams,
    ListResourceFieldsResult, ListUsersParams, ListUsersResult, ListWebhooksResult, PermissionOut,
    RecordOut, RelationParam, ResourceFieldOut, ResourceOut, SortDirection, SortParam, ToolGroup,
    ToolInfo, UpdateFieldParams, UpdateFieldResult, UpdatePermissionParams, UpdatePermissionResult,
    UpdateResourceFieldParams, UpdateResourceFieldResult, UpdateResourceParams,
    UpdateResourceResult, UserOut, ValueKind, WebhookOut, tools,
};

/// The spelling both env flags below accept for "yes".
fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

/// Checks if the MCP server is disabled from the environment variable.
///
/// Mirrors `docs::disabled_from_env`: the opt-out lives with the thing it turns
/// off, so the `server` crate only has to ask.
#[must_use]
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_MCP_SERVER").is_ok_and(|v| truthy(&v))
}

/// Checks if the MCP server should narrow itself to protocol `2026-07-28` and
/// reject older clients, from the environment variable.
#[must_use]
pub fn strict_from_env() -> bool {
    std::env::var("CHARTER_MCP_STRICT").is_ok_and(|v| truthy(&v))
}

/// Role `get_record`/`list_records` act as when checking permissions, from the
/// environment variable.
///
/// Unlike [`strict_from_env`]/[`disabled_from_env`], there is no default: MCP
/// tool calls carry no per-request principal, so guessing a role would risk
/// picking one with more access than intended. `None` (unset, or set to only
/// whitespace) means those two tools must refuse rather than read unscoped.
#[must_use]
pub fn role_from_env() -> Option<String> {
    std::env::var("CHARTER_MCP_ROLE")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::truthy;

    #[test]
    fn truthy_values_are_recognized_case_insensitively() {
        for value in ["1", "true", "TRUE", "on", "On", "yes", " yes "] {
            assert!(truthy(value), "{value:?} should be truthy");
        }
    }

    #[test]
    fn falsy_values_are_rejected() {
        for value in ["0", "false", "no", "off", "garbage", ""] {
            assert!(!truthy(value), "{value:?} should be falsy");
        }
    }
}
