use crate::cli::{assert_json_error, attach_field, cli_yes, create_field, create_resource, id_from_list};
use crate::support::{Cli, World};

async fn arrange_grant_targets(world: &World) -> (String, String) {
    let resource_id = create_resource(world, "posts", "Blog posts").await;
    let field_id = create_field(world, "title", "string", "Title").await;
    attach_field(world, &field_id, &resource_id, false).await;
    world
        .cli(["roles:create", "editor", "Editors", "-n"])
        .await
        .assert_success();
    let roles = world.cli(["roles:list"]).await;
    roles.assert_success();
    (id_from_list(&roles.stdout, "editor"), resource_id)
}

#[tokio::test]
async fn permissions_create_list_view_update_and_delete() {
    // Arrange
    let world = World::fresh().await;
    let (role_id, resource_id) = arrange_grant_targets(&world).await;

    // Act
    let created = world
        .cli([
            "permissions:create",
            &role_id,
            &resource_id,
            "read",
            "title",
            "[]",
            "[]",
            "Read titles",
            "-n",
        ])
        .await;
    let listed = world.cli(["permissions:list"]).await;
    let id = id_from_list(&listed.stdout, "editor");
    let viewed = world.cli(["permissions:view", &id]).await;
    let updated = world.cli(["permissions:update", &id, "-n"]).await;
    let after_update = world.cli(["permissions:view", &id]).await;
    let deleted = cli_yes(&world, &["permissions:delete", &id]).await;
    let after_delete = world.cli(["permissions:list"]).await;

    // Assert
    created.assert_success();
    assert!(created.stderr.contains("Granted read on posts to role editor"));
    listed.assert_success();
    assert!(listed.stdout.contains("editor"));
    assert!(listed.stdout.contains("posts"));
    assert!(listed.stdout.contains("read"));
    viewed.assert_success();
    assert!(viewed.stdout.contains("Read titles"));
    updated.assert_success();
    after_update.assert_success();
    assert!(after_update.stdout.contains("title"));
    deleted.assert_success();
    assert!(deleted.stderr.contains("Permission revoked successfully"));
    after_delete.assert_success();
    assert!(after_delete.stderr.contains("No permissions found"));
}

#[tokio::test]
async fn granting_a_duplicate_permission_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    let (role_id, resource_id) = arrange_grant_targets(&world).await;
    world
        .cli([
            "permissions:create",
            &role_id,
            &resource_id,
            "read",
            "title",
            "[]",
            "[]",
            "Read titles",
            "-n",
        ])
        .await
        .assert_success();

    // Act
    let output = world
        .cli_with(
            Cli::new([
                "permissions:create",
                &role_id,
                &resource_id,
                "read",
                "title",
                "[]",
                "[]",
                "Again",
                "-n",
            ])
            .json(),
        )
        .await;

    // Assert
    assert_json_error(&output, "db.conflict", 4);
}

#[tokio::test]
async fn viewing_an_unknown_permission_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["permissions:view", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}
