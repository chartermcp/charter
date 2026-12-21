use crate::cli::{assert_json_error, id_from_list};
use crate::support::{Cli, World, person};

#[tokio::test]
async fn users_create_list_view_and_update() {
    // Arrange
    let world = World::fresh().await;
    let user = person();
    let renamed = person();

    // Act
    world.create_user(&user.name, &user.email, "password1", &[]).await;
    let listed = world.cli(["users:list"]).await;
    let id = id_from_list(&listed.stdout, &user.email);
    let viewed = world.cli(["users:view", &id]).await;
    let updated = world
        .cli_with(Cli::new(["users:update", &id]).stdin(format!("{}\n\nn\n\ny\n", renamed.name)))
        .await;
    let after_update = world.cli(["users:view", &id]).await;
    let listed_after = world.cli(["users:list"]).await;

    // Assert
    listed.assert_success();
    assert!(listed.stdout.contains(&user.email));
    viewed.assert_success();
    assert!(viewed.stdout.contains(&user.name));
    updated.assert_success();
    assert!(
        updated.stderr.contains("updated successfully"),
        "stderr:\n{}",
        updated.stderr
    );
    after_update.assert_success();
    assert!(after_update.stdout.contains(&renamed.name));
    listed_after.assert_success();
    assert!(listed_after.stdout.contains(&renamed.name));
}

#[tokio::test]
async fn creating_a_user_with_a_taken_email_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    let user = person();
    world.create_user(&user.name, &user.email, "password1", &[]).await;
    let other = person();

    // Act
    let output = world
        .cli_with(Cli::new(["users:create", &other.name, &user.email]).stdin("password1\npassword1\nn\ny\n"))
        .await;
    let listed = world.cli(["users:list"]).await;

    // Assert
    assert_eq!(output.status, 4, "stderr:\n{}", output.stderr);
    assert!(
        output.stderr.contains("error[db.conflict]"),
        "stderr:\n{}",
        output.stderr
    );
    listed.assert_success();
    assert_eq!(listed.stdout.matches(&user.email).count(), 1);
}

#[tokio::test]
async fn creating_a_user_with_an_invalid_email_fails() {
    // Arrange
    let world = World::fresh().await;
    let user = person();

    // Act
    let output = world
        .cli_with(Cli::new(["users:create", &user.name, "not-an-email"]).json())
        .await;

    // Assert
    assert_json_error(&output, "registry.invalid", 1);
}

#[tokio::test]
async fn users_create_without_args_and_no_interaction_cannot_prompt() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world.cli_with(Cli::new(["users:create"]).no_interaction().json()).await;

    // Assert
    assert_json_error(&output, "prompt.input_ended", 7);
}

#[tokio::test]
async fn viewing_an_unknown_user_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["users:view", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}
