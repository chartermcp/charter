//! MCP clients for stdio (`charter mcp:stdio`) and HTTP (`POST /mcp`).

use rmcp::model::{CallToolRequestParams, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

/// MCP protocol version the HTTP transport expects.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// An MCP client talking to `charter mcp:stdio` over the child's stdin/stdout.
pub struct McpStdio(
    /// Running rmcp client for calls the harness does not wrap.
    pub RunningService<RoleClient, ()>,
);

/// What a tool call answered.
#[derive(Debug)]
pub struct Reply {
    /// Whether the tool reported an error.
    pub is_error: bool,
    /// Serialized tool content, or the transport error text.
    pub text: String,
    /// Structured tool content, or `Null` when none was returned.
    pub value: Value,
}

impl Reply {
    /// Panic unless the tool succeeded, then return the structured value.
    ///
    /// # Panics
    ///
    /// Panics when the tool reported an error.
    pub fn assert_ok(&self) -> &Value {
        assert!(!self.is_error, "tool failed: {}", self.text);
        &self.value
    }

    /// Panic unless the tool reported an error.
    ///
    /// # Panics
    ///
    /// Panics when the tool succeeded.
    pub fn assert_error(&self) {
        assert!(self.is_error, "expected an error but the tool answered {}", self.text);
    }
}

impl McpStdio {
    /// Connect an rmcp client to a spawned `mcp:stdio` process.
    ///
    /// # Panics
    ///
    /// Panics when the MCP handshake fails.
    pub async fn connect(stdout: tokio::process::ChildStdout, stdin: tokio::process::ChildStdin) -> Self {
        Self(().serve((stdout, stdin)).await.expect("mcp stdio client connects"))
    }

    /// Call `tool` with a JSON object of arguments.
    ///
    /// # Panics
    ///
    /// Panics when `arguments` is not a JSON object.
    pub async fn call(&self, tool: &'static str, arguments: Value) -> Reply {
        let arguments = arguments.as_object().cloned().expect("arguments are an object");

        let result = match self
            .0
            .call_tool(CallToolRequestParams::new(tool).with_arguments(arguments))
            .await
        {
            Ok(result) => result,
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

    /// Sorted tool names offered by the stdio server.
    pub async fn tool_names(&self) -> Vec<String> {
        let mut names = self
            .tools()
            .await
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// Tools offered by the stdio server.
    ///
    /// # Panics
    ///
    /// Panics when `tools/list` fails.
    pub async fn tools(&self) -> Vec<Tool> {
        self.0.list_all_tools().await.expect("tools are listed")
    }
}

/// JSON-RPC client for `POST /mcp` with a Bearer token.
#[derive(Debug)]
pub struct McpHttp {
    client: reqwest::Client,
    origin: String,
    token: Option<String>,
}

impl McpHttp {
    /// Build a client for `origin`. Pass `None` to omit Authorization.
    #[must_use]
    pub fn new(client: reqwest::Client, origin: String, token: Option<String>) -> Self {
        Self { client, origin, token }
    }

    /// POST a JSON-RPC request with id `1`.
    pub async fn rpc(&self, method: &str, params: Value) -> reqwest::Response {
        self.rpc_with_id(1, method, params).await
    }

    /// POST a JSON-RPC request with the given id.
    ///
    /// # Panics
    ///
    /// Panics when the HTTP request fails.
    pub async fn rpc_with_id(&self, id: u64, method: &str, params: Value) -> reqwest::Response {
        let mut request = self
            .client
            .post(format!("{}/mcp", self.origin))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL_VERSION)
            .json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));

        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }

        request.send().await.expect("mcp http request")
    }

    /// POST a JSON-RPC request and parse the JSON body.
    ///
    /// # Panics
    ///
    /// Panics when the request fails or the body is not JSON.
    pub async fn rpc_json(&self, method: &str, params: Value) -> Value {
        self.rpc(method, params).await.json().await.expect("mcp http json")
    }
}
