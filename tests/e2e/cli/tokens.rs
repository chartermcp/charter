use crate::cli::{assert_json_error, id_from_list};
use crate::support::{Cli, World, person, person_email};

#[tokio::test]
async fn tokens_create_list_and_revoke() {
    // Arrange
    let world = World::fresh().await;
    let user = person();
    world.create_user(&user.name, &user.email, "password1", &[]).await;

    // Act
    let created = world.cli(["tokens:create", &user.email, "laptop"]).await;
    let listed = world.cli(["tokens:list"]).await;
    let id = id_from_list(&listed.stdout, "laptop");
    let revoked = world.cli(["tokens:revoke", &id]).await;
    let after_revoke = world.cli(["tokens:list"]).await;

    // Assert
    created.assert_success();
    assert!(created.stderr.contains("Token `laptop` issued"));
    assert!(created.stdout.contains("v4.local."));
    listed.assert_success();
    assert!(listed.stdout.contains("laptop"));
    assert!(listed.stdout.contains("active"));
    revoked.assert_success();
    assert!(revoked.stderr.contains("Token `laptop` revoked"));
    after_revoke.assert_success();
    assert!(after_revoke.stdout.contains("revoked"));
}

#[tokio::test]
async fn creating_a_token_for_a_missing_user_is_not_found() {
    // Arrange
    let world = World::fresh().await;
    let email = person_email();

    // Act
    let output = world
        .cli_with(Cli::new(["tokens:create", &email, "laptop"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}

#[tokio::test]
async fn revoking_an_unknown_token_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["tokens:revoke", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}
