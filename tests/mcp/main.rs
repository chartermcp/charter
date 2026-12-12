mod config;
mod fields;
mod ledger;
mod permissions;
mod resources;
mod roles;
mod users;

use app::mcp::Charter;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::Value;

/// An MCP client talking to a [`Charter`] server over an in-memory pipe.
pub struct Client(RunningService<RoleClient, ()>);

/// What a tool call answered.
pub struct Reply {
    pub is_error: bool,
    pub text: String,
    pub value: Value,
}

impl Reply {
    pub fn assert_ok(&self) -> &Value {
        assert!(!self.is_error, "tool failed: {}", self.text);
        &self.value
    }

    pub fn assert_error(&self) {
        assert!(self.is_error, "expected an error but the tool answered {}", self.text);
    }

    pub fn assert_error_contains(&self, expected: &str) {
        assert!(self.is_error, "expected an error but the tool answered {}", self.text);
        assert!(
            self.text.contains(expected),
            "expected the error to contain `{expected}`, got `{}`",
            self.text
        );
    }
}

/// Start the server inside the running test and connect to it.
pub async fn connect() -> Client {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let charter = Charter::new();

    tokio::spawn(async move {
        let server = charter.serve(server_io).await.expect("server starts");
        server.waiting().await.expect("server runs");
    });

    Client(().serve(client_io).await.expect("client connects"))
}

impl Client {
    pub async fn call(&self, tool: &'static str, arguments: Value) -> Reply {
        let arguments = arguments.as_object().cloned().expect("arguments are an object");

        let result = match self
            .0
            .call_tool(CallToolRequestParams::new(tool).with_arguments(arguments))
            .await
        {
            Ok(result) => result,
            // Arguments that fail the tool's schema are rejected by the protocol layer.
            Err(error) => {
                return Reply {
                    is_error: true,
                    text: error.to_string(),
                    value: Value::Null,
                };
            }
        };

        Reply {
            is_error: result.is_error.unwrap_or(false),
            text: serde_json::to_string(&result.content).expect("content serializes"),
            value: result.structured_content.unwrap_or(Value::Null),
        }
    }

    pub async fn tool_names(&self) -> Vec<String> {
        let mut names = self
            .0
            .list_all_tools()
            .await
            .expect("tools are listed")
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect::<Vec<_>>();
        names.sort();
        names
    }
}

#[laravel::test]
async fn the_server_offers_a_tool_for_each_console_operation(_app: laravel::Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    let names = client.tool_names().await;

    // Assert
    for expected in [
        "config_export",
        "config_import",
        "fields_attach",
        "fields_create",
        "fields_delete",
        "fields_detach",
        "fields_list",
        "fields_update",
        "fields_update_binding",
        "fields_view",
        "ledger_history",
        "ledger_list",
        "ledger_summary",
        "ledger_view",
        "permissions_grant",
        "permissions_list",
        "permissions_revoke",
        "permissions_update",
        "permissions_view",
        "resources_create",
        "resources_delete",
        "resources_disable",
        "resources_enable",
        "resources_list",
        "resources_view",
        "roles_assign",
        "roles_create",
        "roles_delete",
        "roles_list",
        "roles_revoke",
        "roles_update",
        "roles_view",
        "users_list",
        "users_update",
        "users_view",
    ] {
        assert!(names.iter().any(|name| name == expected), "missing tool `{expected}`");
    }

    assert!(!names.iter().any(|name| name == "users_create"));

    Ok(())
}
