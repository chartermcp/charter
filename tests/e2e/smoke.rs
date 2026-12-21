use crate::support::{FIXTURE, World, person};
use serde_json::json;

#[tokio::test]
async fn fresh_world_runs_cli_on_an_empty_database() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli(["resources:list"]).await;

    // Assert
    output.assert_success();
    assert!(
        output.stderr.contains("No resources found") || output.stdout.is_empty(),
        "expected an empty registry, stdout:\n{}\nstderr:\n{}",
        output.stdout,
        output.stderr
    );
}

#[tokio::test]
async fn serve_answers_up_after_boot() {
    // Arrange
    let world = World::fresh().await;
    world.import(FIXTURE).await.assert_success();
    let user = person();
    world
        .create_user(&user.name, &user.email, "password1", &["admin"])
        .await;
    let token = world.issue_token(&user.email).await;

    // Act
    world.serve().await;
    let up = world.http().get("/up").send().await.expect("GET /up");
    let listed = world.mcp_http(&token).rpc_json("tools/list", json!({})).await;
    let stdio = world.mcp_stdio().await;
    let stdio_tools = stdio.tool_names().await;

    // Assert
    assert!(up.status().is_success(), "GET /up returned {}", up.status());
    assert!(
        listed["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_records")),
        "admin token should list record tools, got {listed}"
    );
    assert!(
        stdio_tools.iter().any(|name| name == "resources_list"),
        "stdio should offer registry tools, got {stdio_tools:?}"
    );
}
