use crate::cli::{assert_json_error, attach_field, cli_yes, create_field, create_resource, id_from_list};
use crate::support::{Cli, World};

#[tokio::test]
async fn fields_create_list_view_attach_update_and_delete() {
    // Arrange
    let world = World::fresh().await;
    let resource_id = create_resource(&world, "posts", "Blog posts").await;

    // Act
    let created = world
        .cli(["fields:create", "title", "string", "Title", "The title", "-n"])
        .await;
    let listed = world.cli(["fields:list"]).await;
    let id = id_from_list(&listed.stdout, "title");
    let viewed = world.cli(["fields:view", &id]).await;
    attach_field(&world, &id, &resource_id, false).await;
    let after_attach = world.cli(["fields:view", &id]).await;
    let updated = world
        .cli_with(Cli::new(["fields:update", &id]).stdin("\n\nHeadline\n\n\n\n"))
        .await;
    let after_update = world.cli(["fields:view", &id]).await;
    let deleted = cli_yes(&world, &["fields:delete", &id]).await;
    let after_delete = world.cli(["fields:list"]).await;

    // Assert
    created.assert_success();
    assert!(created.stderr.contains("Field title created successfully"));
    listed.assert_success();
    assert!(listed.stdout.contains("title"));
    viewed.assert_success();
    assert!(viewed.stdout.contains("Title"));
    after_attach.assert_success();
    assert!(after_attach.stdout.contains("posts"));
    updated.assert_success();
    assert!(updated.stderr.contains("Field updated successfully"));
    after_update.assert_success();
    assert!(after_update.stdout.contains("Headline"));
    deleted.assert_success();
    assert!(deleted.stderr.contains("Field deleted successfully"));
    after_delete.assert_success();
    assert!(after_delete.stderr.contains("No fields found"));
}

#[tokio::test]
async fn creating_a_field_with_an_invalid_type_fails() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["fields:create", "body", "bogus", "-n"]).json())
        .await;
    let listed = world.cli(["fields:list"]).await;

    // Assert
    assert_json_error(&output, "registry.invalid", 1);
    listed.assert_success();
    assert!(listed.stderr.contains("No fields found"));
}

#[tokio::test]
async fn creating_a_duplicate_field_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    create_field(&world, "title", "string", "Title").await;

    // Act
    let output = world
        .cli_with(Cli::new(["fields:create", "title", "string", "Title", "", "-n"]).json())
        .await;

    // Assert
    assert_json_error(&output, "db.conflict", 4);
}

#[tokio::test]
async fn creating_a_reserved_field_name_is_invalid() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["fields:create", "_internal", "string", "-n"]).json())
        .await;

    // Assert
    assert_json_error(&output, "registry.invalid", 1);
}

#[tokio::test]
async fn viewing_an_unknown_field_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["fields:view", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}

#[tokio::test]
async fn attaching_a_field_twice_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    let resource_id = create_resource(&world, "posts", "Blog posts").await;
    let field_id = create_field(&world, "title", "string", "Title").await;
    attach_field(&world, &field_id, &resource_id, false).await;

    // Act
    let output = world
        .cli_with(Cli::new(["fields:attach", &field_id, &resource_id]).json())
        .await;

    // Assert
    assert_json_error(&output, "db.conflict", 4);
}
