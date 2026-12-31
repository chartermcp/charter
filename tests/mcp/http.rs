use app::support::tokens;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::records::{grant_everything, resources, user_with_role};

const PROTOCOL_VERSION: &str = "2025-06-18";

/// A JSON-RPC request to `/mcp`, as a Streamable HTTP client sends it.
async fn rpc(app: &Application, token: Option<&str>, method: &str, params: Value) -> TestResponse {
    let mut request = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", PROTOCOL_VERSION)
        .body(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string());

    if let Some(token) = token {
        request = request.token(token);
    }

    request.await
}

async fn editor_token(app: &Application) -> laravel::Result<String> {
    let resources = resources(app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;

    Ok(tokens::issue(&user, "mcp", Some(3600)).await?.token)
}

fn lists_registry_tools(response: &TestResponse) -> bool {
    tool_names(response).iter().any(|name| name == "resources_list")
}

fn tool_names(response: &TestResponse) -> Vec<String> {
    let mut names = response.json()["result"]["tools"]
        .as_array()
        .expect("a tool list")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[laravel::test]
async fn requests_without_a_valid_token_are_unauthorized(app: Application) -> laravel::Result<()> {
    // Act
    let anonymous = rpc(&app, None, "tools/list", json!({})).await;
    let forged = rpc(&app, Some("garbage"), "tools/list", json!({})).await;

    // Assert
    anonymous
        .assert_unauthorized()
        .assert_header("www-authenticate", "Bearer")
        .assert_json(json!({ "errors": [{ "status": "401", "code": "unauthenticated" }] }));
    forged.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn an_authenticated_caller_initializes_and_lists_their_tools(app: Application) -> laravel::Result<()> {
    // Arrange
    let token = editor_token(&app).await?;

    // Act
    let initialized = rpc(
        &app,
        Some(&token),
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0.0" },
        }),
    )
    .await;
    let listed = rpc(&app, Some(&token), "tools/list", json!({})).await;

    // Assert
    initialized
        .assert_ok()
        .assert_json_path("result.serverInfo.name", "charter");
    listed.assert_ok();
    assert_eq!(
        tool_names(&listed),
        [
            "create_record",
            "delete_record",
            "get_record",
            "list_records",
            "update_record"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn an_authenticated_caller_calls_a_record_tool(app: Application) -> laravel::Result<()> {
    // Arrange
    let token = editor_token(&app).await?;

    // Act
    let created = rpc(
        &app,
        Some(&token),
        "tools/call",
        json!({
            "name": "create_record",
            "arguments": { "resource": "posts", "attributes": { "title": "Over HTTP" } },
        }),
    )
    .await;
    let listed = rpc(
        &app,
        Some(&token),
        "tools/call",
        json!({ "name": "list_records", "arguments": { "resource": "posts" } }),
    )
    .await;

    // Assert
    created
        .assert_ok()
        .assert_json_path("result.structuredContent.data.attributes.title", "Over HTTP");
    listed
        .assert_ok()
        .assert_json_path("result.structuredContent.meta.total", 1);

    Ok(())
}

#[laravel::test]
async fn a_caller_cannot_reach_registry_tools_without_the_admin_role(app: Application) -> laravel::Result<()> {
    // Arrange
    let token = editor_token(&app).await?;

    // Act
    let response = rpc(
        &app,
        Some(&token),
        "tools/call",
        json!({ "name": "resources_list", "arguments": {} }),
    )
    .await;

    // Assert
    response.assert_ok().assert_json_path("error.message", "tool not found");

    Ok(())
}

#[laravel::test]
async fn a_deleted_users_cached_token_is_unauthorized(app: Application) -> laravel::Result<()> {
    // Arrange
    let (user, _) = user_with_role("admin").await?;
    let token = tokens::issue(&user, "mcp", Some(3600)).await?.token;
    // Cache the principal first. Deleting the user cascades the token row, and a cold cache would only see a missing token...
    tokens::authenticate(&token).await?.expect("token is valid");
    user.delete().await?;

    // Act
    let response = rpc(&app, Some(&token), "tools/list", json!({})).await;

    // Assert
    response.assert_unauthorized().assert_json(json!({
        "errors": [{
            "status": "401",
            "code": "unauthenticated",
            "detail": "the token's user no longer exists",
        }]
    }));

    Ok(())
}

#[laravel::test]
async fn registry_tools_follow_the_live_admin_role(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("admin").await?;
    grant_everything(&role, &resources[0]).await?;
    let token = tokens::issue(&user, "mcp", Some(3600)).await?.token;
    let granted = rpc(&app, Some(&token), "tools/list", json!({})).await;

    // The cached principal still names `admin`. Detach skips the cache bust that `remove_role` does...
    user.roles().detach(&role).await?;

    // Act
    let revoked = rpc(&app, Some(&token), "tools/list", json!({})).await;

    let (promoted, _) = user_with_role("member").await?;
    let promoted_token = tokens::issue(&promoted, "mcp", Some(3600)).await?.token;
    let before = rpc(&app, Some(&promoted_token), "tools/list", json!({})).await;
    // The cached principal has no admin role. Attach skips the cache bust that `assign_role` does...
    promoted.roles().attach(&role).await?;
    let after = rpc(&app, Some(&promoted_token), "tools/list", json!({})).await;

    // Assert
    granted.assert_ok();
    assert!(
        lists_registry_tools(&granted),
        "admin role should expose registry tools"
    );
    revoked.assert_ok();
    assert!(
        !lists_registry_tools(&revoked),
        "a revoked admin role should drop registry tools while the token cache still names it, got {:?}",
        tool_names(&revoked)
    );
    assert!(
        tool_names(&revoked).iter().any(|name| name == "list_records"),
        "record tools still follow the cached role"
    );
    before.assert_ok();
    assert!(!lists_registry_tools(&before));
    after.assert_ok();
    assert!(
        lists_registry_tools(&after),
        "a newly granted admin role should expose registry tools before the token cache expires, got {:?}",
        tool_names(&after)
    );

    Ok(())
}
