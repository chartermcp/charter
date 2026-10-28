//! Static paths for the two MCP HTTP mounts.
//!
//! Mirrors `mcp_server`: Resource MCP at `/v1/mcp` (Bearer API key or access
//! token, record tools only) and Admin MCP at `/mcp` (operator, schema tools).
//! Both speak Streamable HTTP JSON-RPC. Always emitted — the server mounts
//! them unless `--no-mcp` is set.

use serde_json::{Map, Value, json};

use crate::schemas::{self, json_request};

const TAG: &str = "mcp";

/// Append `/v1/mcp` and `/mcp`.
///
/// Drops any prior `/v1/mcp/…` entries first. Resource generation may have
/// added `/{id}` and `/import` for a collection named `mcp`, but the router
/// `nest_service("/mcp")` under `/v1` owns that whole prefix.
pub(crate) fn add_mcp_paths(paths: &mut Map<String, Value>) {
    paths.retain(|path, _| !path.starts_with("/v1/mcp/"));
    paths.insert("/v1/mcp".to_owned(), json!({ "post": resource_mcp() }));
    paths.insert("/mcp".to_owned(), json!({ "post": admin_mcp() }));
}

fn resource_mcp() -> Value {
    json!({
        "summary": "Resource MCP",
        "description": "Streamable HTTP Model Context Protocol for record CRUD. \
            Authenticate with `Authorization: Bearer` and a `crt_…` API key or \
            an access token. The call runs as that user, under the same role \
            and permissions as `/v1/{resource}`. Tools: `get_record`, \
            `list_records`, `create_record`, `update_record`, `delete_record`. \
            Send `Content-Type: application/json` and \
            `Accept: application/json, text/event-stream`. The first call is \
            JSON-RPC `initialize`; later calls send the `mcp-session-id` \
            response header. `Host` must be loopback or `CHARTER_BASE_URL`. \
            This mount does not use `CHARTER_MCP_ROLE` and does not require an \
            operator account.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(jsonrpc_schema(), initialize_example("resource-mcp")),
        "responses": mcp_responses(
            "JSON-RPC result. Permission failures are JSON-RPC errors, not HTTP 403.",
        ),
    })
}

fn admin_mcp() -> Value {
    json!({
        "summary": "Admin MCP",
        "description": "Streamable HTTP Model Context Protocol for operators. \
            Requires an operator account, the same gate as `/registry`. Tools \
            shape resources, fields (including attach and detach), permissions, \
            and webhooks. Record reads act as `CHARTER_MCP_ROLE`, so a filter \
            that depends on the caller's claims matches nothing here. Schema \
            tools are not available on `/v1/mcp`.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "requestBody": json_request(jsonrpc_schema(), initialize_example("admin-mcp")),
        "responses": {
            "200": mcp_result("JSON-RPC result"),
            "202": { "description": "Notification accepted (`notifications/initialized` and similar)." },
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an operator, or Host is not allowed"),
        },
    })
}

fn mcp_responses(ok: &str) -> Value {
    json!({
        "200": mcp_result(ok),
        "202": { "description": "Notification accepted (`notifications/initialized` and similar)." },
        "401": schemas::error_response("Authentication required"),
        "403": schemas::error_response("Host is not loopback or CHARTER_BASE_URL"),
    })
}

fn mcp_result(description: &str) -> Value {
    json!({
        "description": description,
        "content": {
            schemas::JSON_MEDIA_TYPE: {
                "schema": {
                    "type": "object",
                    "properties": {
                        "jsonrpc": { "type": "string", "const": "2.0" },
                        "id": {},
                        "result": {}
                    }
                },
                "example": {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "charter-api", "version": "0.0.0" }
                    }
                }
            }
        }
    })
}

fn jsonrpc_schema() -> Value {
    json!({
        "type": "object",
        "required": ["jsonrpc", "method"],
        "properties": {
            "jsonrpc": { "type": "string", "const": "2.0" },
            "id": { "description": "Omitted on notifications" },
            "method": { "type": "string" },
            "params": { "type": "object" }
        }
    })
}

fn initialize_example(client: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": client, "version": "0.0.0" }
        }
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use kernel::db::{PermissionRow, ResourceRow};
    use serde_json::json;
    use uuid::Uuid;

    use crate::build_spec;

    fn resource(name: &str) -> ResourceRow {
        ResourceRow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn permission(resource_id: Uuid, action: &str) -> PermissionRow {
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id,
            role: "agent".to_owned(),
            action: action.to_owned(),
            fields: json!([]),
            filters: None,
            checks: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn mcp_paths_are_always_documented() {
        for include_registry in [false, true] {
            let spec = build_spec(&[], &[], &[], include_registry);
            assert!(
                spec["paths"]["/v1/mcp"]["post"].is_object(),
                "Resource MCP must be in the spec"
            );
            assert!(
                spec["paths"]["/mcp"]["post"].is_object(),
                "Admin MCP must be in the spec"
            );
            let security = &spec["paths"]["/v1/mcp"]["post"]["security"];
            assert!(security[0].get("BearerAuth").is_some());
        }
    }

    #[test]
    fn resource_named_mcp_does_not_leave_item_or_import_paths() {
        let r = resource("mcp");
        let perms = [
            permission(r.id, "create"),
            permission(r.id, "update"),
            permission(r.id, "delete"),
            permission(r.id, "import"),
        ];
        let spec = build_spec(&[r], &[], &perms, false);
        let paths = spec["paths"].as_object().expect("paths object");

        assert!(
            paths.get("/v1/mcp").and_then(|p| p.get("post")).is_some(),
            "Resource MCP POST remains"
        );
        assert!(
            paths.get("/v1/mcp").and_then(|p| p.get("get")).is_none(),
            "resource collection GET must not survive under /v1/mcp"
        );
        assert!(
            !paths.contains_key("/v1/mcp/{id}"),
            "item path must not remain; nest_service owns /v1/mcp/*"
        );
        assert!(
            !paths.contains_key("/v1/mcp/import"),
            "import path must not remain; nest_service owns /v1/mcp/*"
        );
        assert!(
            paths
                .keys()
                .all(|k| k == "/v1/mcp" || !k.starts_with("/v1/mcp")),
            "no other /v1/mcp* paths: {:?}",
            paths
                .keys()
                .filter(|k| k.starts_with("/v1/mcp"))
                .collect::<Vec<_>>()
        );
    }
}
