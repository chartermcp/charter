use crate::support::World;

#[tokio::test]
async fn first_command_on_an_empty_database_auto_migrates() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let listed = world.cli(["resources:list"]).await;
    let fields = world.cli(["fields:list"]).await;

    // Assert
    listed.assert_success();
    assert!(
        listed.stderr.contains("No resources found"),
        "stderr:\n{}",
        listed.stderr
    );
    fields.assert_success();
    assert!(fields.stderr.contains("No fields found"), "stderr:\n{}", fields.stderr);
}
