//! `charter mcp:stdio`: trusted local registry tools.

use std::process::Stdio;
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

use crate::support::{PROTOCOL_VERSION, World};

use super::imported;

#[tokio::test]
async fn stdio_initializes_and_lists_registry_tools() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let client = world.mcp_stdio().await;
    let names = client.tool_names().await;

    // Assert
    for expected in [
        "resources_list",
        "resources_create",
        "resources_view",
        "fields_list",
        "fields_create",
        "fields_view",
        "roles_list",
        "permissions_list",
        "users_list",
        "ledger_list",
        "config_export",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "missing registry tool `{expected}` in {names:?}"
        );
    }
    assert!(
        !names
            .iter()
            .any(|name| name.ends_with("_record") || name.ends_with("_records")),
        "stdio must not offer record tools, got {names:?}"
    );
}

#[tokio::test]
async fn stdio_creates_lists_and_shows_a_resource_and_field() {
    // Arrange
    let world = World::fresh().await;
    let client = world.mcp_stdio().await;

    // Act
    let created_resource = client
        .call(
            "resources_create",
            json!({ "name": "notes", "description": "Scratch notes" }),
        )
        .await;
    let created_field = client
        .call(
            "fields_create",
            json!({
                "name": "headline",
                "content_type": "string",
                "display_name": "Headline",
                "resource": "notes",
                "binding": { "required": true, "searchable": true },
            }),
        )
        .await;
    let listed_resources = client.call("resources_list", json!({})).await;
    let listed_fields = client.call("fields_list", json!({})).await;
    let shown_resource = client.call("resources_view", json!({ "resource": "notes" })).await;
    let shown_field = client.call("fields_view", json!({ "field": "headline" })).await;

    // Assert
    assert_eq!(created_resource.assert_ok()["resource"]["name"], "notes");
    assert_eq!(created_field.assert_ok()["field"]["name"], "headline");

    let resources = listed_resources.assert_ok()["resources"]
        .as_array()
        .expect("resources list");
    assert!(
        resources.iter().any(|resource| resource["name"] == "notes"),
        "created resource missing from list: {listed_resources:?}"
    );

    let fields = listed_fields.assert_ok()["fields"].as_array().expect("fields list");
    assert!(
        fields.iter().any(|field| field["name"] == "headline"),
        "created field missing from list: {listed_fields:?}"
    );

    let viewed = shown_resource.assert_ok();
    assert_eq!(viewed["resource"]["name"], "notes");
    assert!(
        viewed["fields"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(|field| field["name"] == "headline")),
        "attached field missing from resources_view: {viewed}"
    );
    assert_eq!(shown_field.assert_ok()["field"]["name"], "headline");
}

#[tokio::test]
async fn stdio_unknown_resource_is_an_error() {
    // Arrange
    let world = imported().await;
    let client = world.mcp_stdio().await;

    // Act
    let reply = client.call("resources_view", json!({ "resource": "ghosts" })).await;

    // Assert
    reply.assert_error();
    assert!(
        reply.text.contains("no resource `ghosts`") || reply.text.contains("ghosts"),
        "expected an unknown-resource error, got {}",
        reply.text
    );
}

#[tokio::test]
async fn stdio_invalid_tool_args_are_rejected() {
    // Arrange
    let world = World::fresh().await;
    let client = world.mcp_stdio().await;

    // Act
    let missing_name = client.call("resources_create", json!({})).await;
    let bad_type = client
        .call("fields_create", json!({ "name": "shade", "content_type": "colour" }))
        .await;
    let listed = client.call("resources_list", json!({})).await;

    // Assert
    missing_name.assert_error();
    bad_type.assert_error();
    assert!(
        bad_type.text.contains("colour") || bad_type.text.contains("content type"),
        "expected an invalid content type error, got {}",
        bad_type.text
    );
    assert_eq!(
        listed.assert_ok()["count"],
        0,
        "invalid creates must not write a resource"
    );
}

#[tokio::test]
async fn stdio_stdout_is_protocol_only() {
    // Arrange
    let world = World::fresh().await;
    world.cli(["resources:list"]).await.assert_success();

    let mut child = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_charter"))
            .current_dir(world.workdir())
            .arg("mcp:stdio")
            .env_clear()
            .envs(stdio_env(&world))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn charter mcp:stdio"),
    );

    let mut stdin = child.0.stdin.take().expect("mcp stdin");
    let stdout = child.0.stdout.take().expect("mcp stdout");
    let mut stderr = child.0.stderr.take().expect("mcp stderr");

    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1.0.0" },
        }
    });
    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });

    // Act
    stdin
        .write_all(format!("{initialize}\n{initialized}\n{list}\n").as_bytes())
        .await
        .expect("write mcp requests");
    stdin.flush().await.expect("flush mcp stdin");

    let mut stdout_reader = BufReader::new(stdout);
    let mut stdout_lines = Vec::new();
    timeout(Duration::from_secs(15), async {
        loop {
            let mut line = String::new();
            let read = stdout_reader.read_line(&mut line).await.expect("read stdout");
            if read == 0 {
                break;
            }
            if !line.trim().is_empty() {
                stdout_lines.push(line);
            }
            if stdout_lines.len() >= 2 {
                break;
            }
        }
    })
    .await
    .expect("mcp stdio answers initialize and tools/list");

    drop(stdin);
    let _ = child.0.start_kill();
    let _ = child.0.wait().await;

    let mut stderr_text = String::new();
    stderr.read_to_string(&mut stderr_text).await.expect("read stderr");

    // Assert
    assert!(
        !stdout_lines.is_empty(),
        "stdout should carry JSON-RPC replies, stderr:\n{stderr_text}"
    );
    for line in &stdout_lines {
        let value: serde_json::Value = serde_json::from_str(line.trim())
            .unwrap_or_else(|error| panic!("stdout is not JSON-RPC ({error}): {line}\nstderr:\n{stderr_text}"));
        assert_eq!(value["jsonrpc"], "2.0", "stdout line is not JSON-RPC: {line}");
        assert!(
            !line.contains("Charter MCP server is running"),
            "status leaked onto stdout: {line}"
        );
    }
    assert!(
        stderr_text.contains("Charter MCP server is running on stdio."),
        "status should be written to stderr, got:\n{stderr_text}"
    );
}

struct KillOnDrop(tokio::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

fn stdio_env(world: &World) -> Vec<(String, String)> {
    let mut env = Vec::new();
    for key in [
        "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TMP", "TEMP", "TZ",
    ] {
        if let Ok(value) = std::env::var(key) {
            env.push((key.to_string(), value));
        }
    }

    let port = world.port().to_string();
    for (key, value) in [
        ("APP_ENV", "local"),
        ("APP_KEY", world.app_key()),
        ("APP_DEBUG", "false"),
        ("APP_URL", world.origin()),
        ("DATABASE_URL", world.database_url()),
        ("DB_CONNECTION", "postgres"),
        ("CHARTER_AUTO_MIGRATE", "true"),
        ("CHARTER_ALLOW_SIGNUP", "false"),
        ("CHARTER_AUTH_MODE", "password"),
        ("CHARTER_LICENSE", ""),
        ("QUEUE_CONNECTION", "sync"),
        ("CACHE_STORE", "database"),
        ("SESSION_DRIVER", "database"),
        ("OTEL_SDK_DISABLED", "true"),
        ("SERVER_HOST", "127.0.0.1"),
        ("SERVER_PORT", port.as_str()),
        ("BCRYPT_ROUNDS", "4"),
        ("LOG_LEVEL", "error"),
        ("LOG_CHANNEL", "stderr"),
        ("MAIL_MAILER", "log"),
        ("TERM", "xterm"),
    ] {
        env.push((key.to_string(), value.to_string()));
    }

    env
}
