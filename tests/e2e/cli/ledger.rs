use crate::cli::assert_json_error;
use crate::support::{Cli, World};

#[tokio::test]
async fn ledger_list_view_history_and_summary_follow_cli_writes() {
    // Arrange
    let world = World::fresh().await;
    world
        .cli(["roles:create", "editor", "Editors", "-n"])
        .await
        .assert_success();

    // Act
    let listed = world.cli(["ledger:list", "--json"]).await;
    let entries = listed.json();
    let id = entries[0]["id"].as_str().expect("ledger id").to_string();
    let viewed = world.cli(["ledger:view", &id, "--json"]).await;
    let history = world.cli(["ledger:history", "role:editor"]).await;
    let summary = world.cli(["ledger:summary"]).await;

    // Assert
    listed.assert_success();
    assert!(
        entries
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["action"] == "role.created")),
        "ledger json:\n{entries}"
    );
    viewed.assert_success();
    let entry = viewed.json();
    assert_eq!(entry["id"], id);
    assert_eq!(entry["action"], "role.created");
    history.assert_success();
    assert!(history.stdout.contains("role.created"));
    assert!(history.stderr.contains("role:editor"));
    summary.assert_success();
    assert!(summary.stdout.contains("role.created"));
}

#[tokio::test]
async fn viewing_an_unknown_ledger_prefix_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli_with(Cli::new(["ledger:view", "ffffffff"]).json()).await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}
