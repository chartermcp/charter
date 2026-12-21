//! HTTP `POST /mcp`: token auth, admin vs member tool lists, deleted users.

use serde_json::json;
use tokio_postgres::NoTls;

use crate::support::{World, person};

use super::{
    PASSWORD, assert_tool_failed, call_tool, imported, initialize, is_record_tool, is_registry_tool, listed_tool_names,
};

#[tokio::test]
async fn mcp_http_without_a_token_is_unauthorized() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.mcp_http_anonymous().rpc("tools/list", json!({})).await;

    // Assert
    assert_eq!(response.status(), 401);
    assert_eq!(
        response
            .headers()
            .get("www-authenticate")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer")
    );
    let body: serde_json::Value = response.json().await.expect("401 json");
    assert_eq!(body["errors"][0]["code"], "unauthenticated");
}

#[tokio::test]
async fn mcp_http_with_a_bad_token_is_unauthorized() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.mcp_http("garbage").rpc("tools/list", json!({})).await;

    // Assert
    assert_eq!(response.status(), 401);
    let body: serde_json::Value = response.json().await.expect("401 json");
    assert_eq!(body["errors"][0]["code"], "unauthenticated");
}

#[tokio::test]
async fn member_token_lists_record_tools_only() {
    // Arrange
    let world = imported().await;
    let member = person();
    world
        .create_user(&member.name, &member.email, PASSWORD, &["editor"])
        .await;
    let token = world.issue_token(&member.email).await;
    world.serve().await;
    let mcp = world.mcp_http(&token);

    // Act
    let initialized = initialize(&mcp).await;
    let listed = mcp.rpc_json("tools/list", json!({})).await;
    let names = listed_tool_names(&listed);
    let registry = call_tool(&mcp, "resources_list", json!({})).await;

    // Assert
    assert_eq!(initialized["result"]["serverInfo"]["name"], "charter");
    assert!(
        names.iter().any(|name| name == "list_records"),
        "member should get record tools, got {names:?}"
    );
    assert!(
        names.iter().all(|name| is_record_tool(name)),
        "member token should list record tools only, got {names:?}"
    );
    assert!(
        !names.iter().any(|name| name == "resources_list"),
        "resources_list must not be offered to a member, got {names:?}"
    );
    assert_tool_failed(&registry);
    assert!(
        super::tool_error_text(&registry).contains("tool not found") || registry.get("error").is_some(),
        "calling a registry tool as a member should fail, got {registry}"
    );
}

#[tokio::test]
async fn admin_token_lists_registry_and_record_tools() {
    // Arrange
    let world = imported().await;
    let admin = person();
    world.create_user(&admin.name, &admin.email, PASSWORD, &["admin"]).await;
    let token = world.issue_token(&admin.email).await;
    world.serve().await;
    let mcp = world.mcp_http(&token);

    // Act
    let listed = mcp.rpc_json("tools/list", json!({})).await;
    let names = listed_tool_names(&listed);
    let resources = call_tool(&mcp, "resources_list", json!({})).await;

    // Assert
    assert!(
        names.iter().any(|name| name == "resources_list"),
        "admin should get registry tools, got {names:?}"
    );
    assert!(
        names.iter().any(|name| name == "list_records"),
        "admin with grants should get record tools, got {names:?}"
    );
    assert!(
        names.iter().any(|name| is_registry_tool(name)),
        "admin tool list should include registry tools, got {names:?}"
    );
    assert!(
        names.iter().any(|name| is_record_tool(name)),
        "admin tool list should include record tools, got {names:?}"
    );
    let listed_resources = super::structured(&resources);
    assert!(
        listed_resources["resources"]
            .as_array()
            .is_some_and(|resources| resources.iter().any(|resource| resource["name"] == "posts")),
        "admin resources_list should include posts, got {resources}"
    );
}

#[tokio::test]
async fn deleted_users_cached_token_is_unauthorized() {
    // Arrange
    let world = imported().await;
    let admin = person();
    world.create_user(&admin.name, &admin.email, PASSWORD, &["admin"]).await;
    let token = world.issue_token(&admin.email).await;
    world.serve().await;
    let mcp = world.mcp_http(&token);

    let warmed = mcp.rpc("tools/list", json!({})).await;
    assert_eq!(warmed.status(), 200, "token should work before the user is deleted");

    // CLI has no users:delete, so the row is removed in the test database after the token is cached.
    delete_user(&world, &admin.email).await;

    // Act
    let response = mcp.rpc("tools/list", json!({})).await;

    // Assert
    assert_eq!(response.status(), 401);
    let body: serde_json::Value = response.json().await.expect("401 json");
    assert_eq!(body["errors"][0]["code"], "unauthenticated");
}

async fn delete_user(world: &World, email: &str) {
    let (client, connection) = tokio_postgres::connect(world.database_url(), NoTls)
        .await
        .expect("connect to the test database");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let deleted = client
        .execute("DELETE FROM users WHERE email = $1", &[&email])
        .await
        .expect("delete user");
    assert_eq!(deleted, 1, "expected to delete `{email}`");
}
