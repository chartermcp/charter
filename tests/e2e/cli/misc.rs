use crate::support::{Cli, World};

#[tokio::test]
async fn mcp_instructions_print_client_registration_commands() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli(["mcp:instructions"]).await;

    // Assert
    output.assert_success();
    assert!(output.stdout.contains("claude mcp add charter --"));
    assert!(output.stdout.contains("codex mcp add charter --"));
    assert!(output.stdout.contains("mcp:stdio"));
    assert!(output.stdout.contains("/mcp endpoint"));
}

#[tokio::test]
async fn license_status_reports_a_private_local_host() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let table = world.cli(["license:status"]).await;
    let json = world.cli_with(Cli::new(["license:status"]).json()).await;

    // Assert
    table.assert_success();
    assert!(table.stdout.contains("private"));
    assert!(table.stdout.contains("local"));
    json.assert_success();
    let body = json.json();
    assert_eq!(body["host_class"], "private");
    assert_eq!(body["status"], "local");
}
