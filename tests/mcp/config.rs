use app::models::{Field, Resource, Role};
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

const CONFIG: &str = r#"
[[fields]]
name = "title"
type = "string"

[[resources]]
name = "posts"
fields = [{ field = "title", required = true }]

[[permissions]]
resourceName = "posts"
role = "editor"
action = "read"
fields = ["title"]
"#;

#[laravel::test]
async fn importing_previews_by_default_and_writes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    let reply = client.call("config_import", json!({ "toml": CONFIG })).await;

    // Assert
    let result = reply.assert_ok();
    assert_eq!(result["applied"], false);
    assert!(result["changes"].as_array().unwrap().len() >= 4);

    app.assert_database_count("_resources", 0).await;
    app.assert_database_count("_fields", 0).await;

    Ok(())
}

#[laravel::test]
async fn importing_with_apply_writes_the_changes(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    let reply = client
        .call("config_import", json!({ "toml": CONFIG, "apply": true }))
        .await;

    // Assert
    assert_eq!(reply.assert_ok()["applied"], true);
    Resource::find_live_by_name_or_fail("posts").await?;
    Field::find_live_by_name_or_fail("title").await?;
    assert!(Role::find_live_by_name("editor").await?.is_some());

    // Act
    let again = client
        .call("config_import", json!({ "toml": CONFIG, "apply": true }))
        .await;
    assert_eq!(again.assert_ok()["applied"], false);
    assert_eq!(again.value["changes"].as_array().unwrap().len(), 0);

    Ok(())
}

#[laravel::test]
async fn pruning_needs_an_explicit_confirmation(_app: Application) -> laravel::Result<()> {
    // Act
    let client = connect().await;
    client
        .call("config_import", json!({ "toml": CONFIG, "apply": true }))
        .await
        .assert_ok();

    client
        .call("config_import", json!({ "toml": "", "apply": true, "prune": true }))
        .await
        .assert_error_contains("confirm_prune");
    Resource::find_live_by_name_or_fail("posts").await?;

    let preview = client.call("config_import", json!({ "toml": "", "prune": true })).await;
    assert_eq!(preview.assert_ok()["applied"], false);
    assert!(!preview.value["changes"].as_array().unwrap().is_empty());
    Resource::find_live_by_name_or_fail("posts").await?;

    client
        .call(
            "config_import",
            json!({ "toml": "", "apply": true, "prune": true, "confirm_prune": true }),
        )
        .await
        .assert_ok();
    assert!(Resource::find_live_by_name_or_fail("posts").await.is_err());

    Ok(())
}

#[laravel::test]
async fn importing_reports_every_problem_in_a_bad_file(app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    client
        .call("config_import", json!({ "toml": "[[resources\n", "apply": true }))
        .await
        .assert_error_contains("could not parse");

    client
        .call(
            "config_import",
            json!({ "toml": "[[permissions]]\nresourceName = \"ghosts\"\nrole = \"editor\"\naction = \"read\"\n", "apply": true }),
        )
        .await
        .assert_error_contains("unknown resource `ghosts`");

    // Assert
    app.assert_database_count("_resources", 0).await;

    Ok(())
}

#[laravel::test]
async fn exporting_returns_the_registry_as_toml(_app: Application) -> laravel::Result<()> {
    // Act
    let client = connect().await;
    client
        .call("config_import", json!({ "toml": CONFIG, "apply": true }))
        .await
        .assert_ok();

    let reply = client.call("config_export", json!({})).await;
    let toml = reply.assert_ok()["toml"].as_str().unwrap();

    // Assert
    assert!(toml.contains("name = \"posts\""));
    assert!(toml.contains("name = \"title\""));

    Ok(())
}
