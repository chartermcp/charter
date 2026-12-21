use std::fs;

use crate::cli::{assert_json_error, cli_yes, create_resource, id_from_list};
use crate::support::{Cli, World};

#[tokio::test]
async fn resources_create_list_view_disable_enable_and_delete() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let created = world
        .cli([
            "resources:create",
            "posts",
            "true",
            "Blog posts",
            "false",
            "false",
            "-n",
        ])
        .await;
    let listed = world.cli(["resources:list"]).await;
    let id = id_from_list(&listed.stdout, "posts");
    let viewed = world.cli(["resources:view", &id]).await;
    let disabled = cli_yes(&world, &["resources:disable", &id]).await;
    let after_disable = world.cli(["resources:view", &id]).await;
    let enabled = cli_yes(&world, &["resources:enable", &id]).await;
    let after_enable = world.cli(["resources:view", &id]).await;
    let deleted = cli_yes(&world, &["resources:delete", &id]).await;
    let after_delete = world.cli(["resources:list"]).await;

    // Assert
    created.assert_success();
    assert!(created.stderr.contains("Resource posts created successfully"));
    listed.assert_success();
    assert!(listed.stdout.contains("posts"));
    assert!(listed.stdout.contains("Blog posts"));
    viewed.assert_success();
    assert!(viewed.stdout.contains("posts"));
    assert!(viewed.stdout.contains(&id));
    disabled.assert_success();
    assert!(disabled.stderr.contains("Resource disabled successfully"));
    after_disable.assert_success();
    assert!(after_disable.stdout.contains("No"));
    enabled.assert_success();
    assert!(enabled.stderr.contains("Resource enabled successfully"));
    after_enable.assert_success();
    assert!(after_enable.stdout.contains("Yes"));
    deleted.assert_success();
    assert!(deleted.stderr.contains("Resource deleted successfully"));
    after_delete.assert_success();
    assert!(
        after_delete.stderr.contains("No resources found"),
        "deleted resource should leave the list empty, stdout:\n{}\nstderr:\n{}",
        after_delete.stdout,
        after_delete.stderr
    );
}

#[tokio::test]
async fn viewing_an_unknown_resource_is_not_found() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["resources:view", "00000000-0000-7000-8000-000000000000"]).json())
        .await;

    // Assert
    assert_json_error(&output, "lookup.not_found", 3);
}

#[tokio::test]
async fn creating_a_duplicate_resource_is_a_conflict() {
    // Arrange
    let world = World::fresh().await;
    create_resource(&world, "posts", "Blog posts").await;

    // Act
    let output = world
        .cli_with(Cli::new(["resources:create", "posts", "true", "Again", "false", "false", "-n"]).json())
        .await;
    let listed = world.cli(["resources:list"]).await;
    let exported_path = world.workdir().join("after-conflict.toml");
    let exported = world
        .cli([
            "config:export",
            "--path",
            exported_path.to_str().expect("export path is utf-8"),
        ])
        .await;

    // Assert
    assert_json_error(&output, "db.conflict", 4);
    listed.assert_success();
    exported.assert_success();
    let document: toml::Value =
        toml::from_str(&fs::read_to_string(&exported_path).expect("exported toml")).expect("export is valid toml");
    let mut posts = document
        .get("resources")
        .and_then(toml::Value::as_array)
        .expect("exported resources")
        .iter()
        .filter(|resource| resource.get("name").and_then(toml::Value::as_str) == Some("posts"));
    let post = posts.next().expect("posts resource remains after conflict");
    assert!(
        posts.next().is_none(),
        "duplicate create must leave a single posts resource"
    );
    assert_eq!(
        post.get("description").and_then(toml::Value::as_str),
        Some("Blog posts")
    );
}

#[tokio::test]
async fn creating_a_reserved_resource_name_is_invalid() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let reserved = world
        .cli_with(Cli::new(["resources:create", "auth_users", "true", "", "false", "false", "-n"]).json())
        .await;
    let system = world
        .cli_with(Cli::new(["resources:create", "_secret", "true", "", "false", "false", "-n"]).json())
        .await;
    let listed = world.cli(["resources:list"]).await;

    // Assert
    assert_json_error(&reserved, "registry.invalid", 1);
    assert_json_error(&system, "registry.invalid", 1);
    listed.assert_success();
    assert!(listed.stderr.contains("No resources found"));
}
