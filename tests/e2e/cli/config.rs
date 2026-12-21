use std::fs;

use crate::cli::assert_json_error;
use crate::support::{Cli, FIXTURE, World, fixture_path};

#[tokio::test]
async fn config_import_dry_run_does_not_write_and_apply_does() {
    // Arrange
    let world = World::fresh().await;
    let fixture = fixture_path(FIXTURE.as_ref());
    let path = fixture.to_str().expect("fixture path is utf-8");

    // Act
    let dry_run = world.cli(["config:import", "--path", path]).await;
    let before_apply = world.cli(["resources:list"]).await;
    let applied = world.cli(["config:import", "--path", path, "--apply"]).await;
    let after_apply = world.cli(["resources:list"]).await;
    let exported_path = world.workdir().join("exported.toml");
    let exported = world
        .cli(["config:export", "--path", exported_path.to_str().expect("utf-8")])
        .await;
    let round_trip = world
        .cli(["config:import", "--path", exported_path.to_str().expect("utf-8")])
        .await;

    // Assert
    dry_run.assert_success();
    assert!(dry_run.stderr.contains("Dry run"));
    before_apply.assert_success();
    assert!(before_apply.stderr.contains("No resources found"));
    applied.assert_success();
    assert!(applied.stderr.contains("Imported"));
    after_apply.assert_success();
    assert!(after_apply.stdout.contains("posts"));
    assert!(after_apply.stdout.contains("pages"));
    exported.assert_success();
    let toml = fs::read_to_string(&exported_path).expect("exported toml");
    assert!(toml.contains("name = \"posts\""));
    round_trip.assert_success();
    assert!(round_trip.stdout.contains("No changes"));
}

#[tokio::test]
async fn config_import_prune_without_yes_is_refused() {
    // Arrange
    let world = World::fresh().await;
    world.import(FIXTURE).await.assert_success();
    let reduced = world.workdir().join("reduced.toml");
    fs::write(
        &reduced,
        r#"
[[fields]]
name = "title"
type = "string"

[[resources]]
name = "posts"
fields = [{ field = "title" }]
"#,
    )
    .expect("write reduced config");
    let path = reduced.to_str().expect("utf-8");

    // Act
    let refused = world
        .cli_with(Cli::new(["config:import", "--path", path, "--apply", "--prune"]).json())
        .await;
    let still_there = world.cli(["resources:list"]).await;
    let pruned = world
        .cli(["config:import", "--path", path, "--apply", "--prune", "--yes"])
        .await;
    let after_prune = world.cli(["resources:list"]).await;

    // Assert
    assert_json_error(&refused, "args.confirmation_required", 6);
    still_there.assert_success();
    assert!(still_there.stdout.contains("pages"));
    pruned.assert_success();
    after_prune.assert_success();
    assert!(after_prune.stdout.contains("posts"));
    assert!(!after_prune.stdout.contains("pages"));
}

#[tokio::test]
async fn config_import_missing_file_is_not_found() {
    // Arrange
    let world = World::fresh().await;
    let missing = world.workdir().join("missing-charter.toml");

    // Act
    let output = world
        .cli_with(Cli::new(["config:import", "--path", missing.to_str().expect("utf-8")]).json())
        .await;

    // Assert
    assert_json_error(&output, "file.not_found", 3);
}

#[tokio::test]
async fn config_import_rejects_bad_toml() {
    // Arrange
    let world = World::fresh().await;
    let broken = world.workdir().join("broken.toml");
    fs::write(&broken, "[[resources\n").expect("write broken toml");

    // Act
    let output = world
        .cli_with(Cli::new(["config:import", "--path", broken.to_str().expect("utf-8")]).json())
        .await;
    let listed = world.cli(["resources:list"]).await;

    // Assert
    assert_json_error(&output, "import.parse_failed", 1);
    listed.assert_success();
    assert!(listed.stderr.contains("No resources found"));
}

#[tokio::test]
async fn config_import_rejects_a_yaml_path() {
    // Arrange
    let world = World::fresh().await;

    // Act
    let output = world
        .cli_with(Cli::new(["config:import", "--path", "schema.yaml"]).json())
        .await;

    // Assert
    assert_json_error(&output, "config.invalid_file", 5);
}
