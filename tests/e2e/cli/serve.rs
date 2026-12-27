use crate::support::World;

#[tokio::test]
async fn help_serve_lists_tls_flags() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli(["help", "serve"]).await;

    // Assert
    output.assert_success();
    let help = format!("{}{}", output.stdout, output.stderr);
    assert!(help.contains("--host"), "{help}");
    assert!(help.contains("--port"), "{help}");
    assert!(help.contains("--tls-cert"), "{help}");
    assert!(help.contains("--tls-key"), "{help}");
    assert!(help.contains("--tls-client-ca"), "{help}");
}
