use crate::cli::{assert_json_error, cli_yes, id_from_list};
use crate::support::{Cli, World, person};

#[tokio::test]
async fn roles_create_list_view_update_assign_revoke_and_delete() {
    // Arrange
    let world = World::fresh().await;
    let user = person();
    world.create_user(&user.name, &user.email, "password1", &[]).await;

    // Act
    let created = world.cli(["roles:create", "editor", "Editors", "-n"]).await;
    let listed = world.cli(["roles:list"]).await;
    let role_id = id_from_list(&listed.stdout, "editor");
    let viewed = world.cli(["roles:view", &role_id]).await;
    let updated = world
        .cli_with(Cli::new(["roles:update", &role_id]).stdin("writer\nCan write\ny\n"))
        .await;
    let after_update = world.cli(["roles:view", &role_id]).await;
    let users = world.cli(["users:list"]).await;
    let user_id = id_from_list(&users.stdout, &user.email);
    let assigned = world.cli(["roles:assign", &role_id, &user_id]).await;
    let after_assign = world.cli(["users:view", &user_id]).await;
    let revoked = cli_yes(&world, &["roles:revoke", &role_id, &user_id]).await;
    let after_revoke = world.cli(["users:view", &user_id]).await;
    let deleted = cli_yes(&world, &["roles:delete", &role_id]).await;
    let after_delete = world.cli(["roles:list"]).await;

    // Assert
    created.assert_success();
    assert!(created.stderr.contains("Role editor created successfully"));
    listed.assert_success();
    assert!(listed.stdout.contains("editor"));
    viewed.assert_success();
    assert!(viewed.stdout.contains("Editors"));
    updated.assert_success();
    assert!(updated.stderr.contains("Role writer updated successfully"));
    after_update.assert_success();
    assert!(after_update.stdout.contains("writer"));
    assert!(after_update.stdout.contains("Can write"));
    assigned.assert_success();
    after_assign.assert_success();
    assert!(after_assign.stdout.contains("writer"));
    revoked.assert_success();
    after_revoke.assert_success();
    assert!(after_revoke.stdout.contains("No roles assigned to this user."));
    deleted.assert_success();
    after_delete.assert_success();
    assert!(after_delete.stderr.contains("No roles found"));
}

#[tokio::test]
async fn creating_a_duplicate_role_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    world
        .cli(["roles:create", "editor", "Editors", "-n"])
        .await
        .assert_success();

    // Act
    let output = world
        .cli_with(Cli::new(["roles:create", "editor", "Again", "-n"]).json())
        .await;

    // Assert
    assert_json_error(&output, "db.conflict", 4);
}

#[tokio::test]
async fn viewing_an_unknown_role_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["roles:view", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}
