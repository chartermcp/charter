use laravel::testing::prelude::*;

#[laravel::test]
async fn mcp_instructions_print_a_registration_command_for_each_client(app: Application) -> laravel::Result<()> {
    // Act
    let output = app.command("mcp:instructions").await;

    // Assert
    output
        .assert_successful()
        .assert_output_contains("claude mcp add charter --")
        .assert_output_contains("codex mcp add charter --")
        .assert_output_contains("code --add-mcp")
        .assert_output_contains("\"mcpServers\"")
        .assert_output_contains("mcp:stdio")
        .assert_output_missing("mcp:serve");

    Ok(())
}

#[laravel::test]
async fn mcp_instructions_point_remote_clients_at_the_http_endpoint(app: Application) -> laravel::Result<()> {
    // Act
    let output = app.command("mcp:instructions").await;

    // Assert
    output
        .assert_successful()
        .assert_output_contains("/mcp endpoint")
        .assert_output_contains("Authorization: Bearer <token>")
        .assert_output_contains("CHARTER_MCP_ADMIN_ROLE");

    Ok(())
}
