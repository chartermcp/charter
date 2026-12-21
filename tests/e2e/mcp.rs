//! Black-box MCP tests: stdio registry tools and HTTP `/mcp` record tools.

mod http;
mod records;
mod stdio;

use serde_json::{Value, json};

use crate::support::{FIXTURE, McpHttp, PROTOCOL_VERSION, World};

/// Password used for every e2e user created through `users:create`.
pub(crate) const PASSWORD: &str = "password1";

const REGISTRY_PREFIXES: [&str; 7] = [
    "resources_",
    "fields_",
    "roles_",
    "permissions_",
    "users_",
    "ledger_",
    "config_",
];

const RECORD_TOOLS: [&str; 5] = [
    "create_record",
    "delete_record",
    "get_record",
    "list_records",
    "update_record",
];

/// Fresh world with the default fixture imported.
pub(crate) async fn imported() -> World {
    let world = World::fresh().await;
    world.import(FIXTURE).await.assert_success();
    world
}

/// Tool names from a `tools/list` JSON-RPC response, sorted.
pub(crate) fn listed_tool_names(listed: &Value) -> Vec<String> {
    let mut names = listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list missing tools: {listed}"))
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    names.sort();
    names
}

pub(crate) fn is_registry_tool(name: &str) -> bool {
    REGISTRY_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

pub(crate) fn is_record_tool(name: &str) -> bool {
    RECORD_TOOLS.contains(&name)
}

/// Call a tool over HTTP `/mcp` and return the JSON-RPC body.
pub(crate) async fn call_tool(mcp: &McpHttp, name: &str, arguments: Value) -> Value {
    mcp.rpc_json("tools/call", json!({ "name": name, "arguments": arguments }))
        .await
}

/// Structured content of a successful tool call.
pub(crate) fn structured(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "tool call returned a JSON-RPC error: {response}"
    );
    assert_ne!(response["result"]["isError"], true, "tool failed: {response}");
    &response["result"]["structuredContent"]
}

/// A tool call that must fail as a tool error or a JSON-RPC error.
pub(crate) fn assert_tool_failed(response: &Value) {
    let rpc_error = response.get("error").is_some();
    let tool_error = response["result"]["isError"] == true;
    assert!(
        rpc_error || tool_error,
        "expected a tool or JSON-RPC error, got {response}"
    );
}

pub(crate) fn tool_error_text(response: &Value) -> String {
    if let Some(error) = response.get("error") {
        return error.to_string();
    }
    response["result"]["content"].to_string()
}

/// User id from `users:list` for `email`.
pub(crate) async fn user_id(world: &World, email: &str) -> String {
    let listed = world.cli(["users:list"]).await;
    listed.assert_success();
    id_on_line(&listed.stdout, email)
}

fn id_on_line(output: &str, needle: &str) -> String {
    for line in output.lines() {
        if !line.contains(needle) {
            continue;
        }
        if let Some(id) = uuid_in(line) {
            return id;
        }
    }
    panic!("no id for `{needle}` in:\n{output}");
}

fn uuid_in(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|token| {
        let token = token.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
        if token.len() == 36 && token.chars().filter(|c| *c == '-').count() == 4 {
            Some(token.to_string())
        } else {
            None
        }
    })
}

pub(crate) async fn initialize(mcp: &McpHttp) -> Value {
    mcp.rpc_json(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1.0.0" },
        }),
    )
    .await
}
