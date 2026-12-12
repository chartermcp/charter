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
        .assert_output_contains("mcp:serve");

    Ok(())
}
