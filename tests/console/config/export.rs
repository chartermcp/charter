use app::models::{Field, Resource};
use laravel::event;
use laravel::testing::prelude::*;

use super::{FULL, SAMPLE, TempConfig};

#[laravel::test]
async fn exporting_writes_the_registry_as_toml(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let source = TempConfig::with(SAMPLE);
    app.command(&source.import("--apply")).await.assert_successful();

    let export = TempConfig::missing();
    app.command(&export.export())
        .await
        .assert_successful()
        .assert_error_output_contains("Exported configuration");

    let text = export.read();
    assert!(text.contains("[[resources]]"));
    assert!(text.contains("[[fields]]"));
    assert!(text.contains("[[permissions]]"));
    assert!(text.contains("resourceName = \"posts\""));
    assert!(text.contains("enumValues"));
    assert!(
        !text.contains("name = \"auth_users\""),
        "auth_users is never exported as a resource"
    );
    assert!(
        text.contains("resource = \"auth_users\""),
        "relations to auth_users are kept"
    );
    Ok(())
}

#[laravel::test]
async fn an_export_imports_back_with_no_changes(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let source = TempConfig::with(SAMPLE);
    app.command(&source.import("--apply")).await.assert_successful();

    let export = TempConfig::missing();
    app.command(&export.export()).await.assert_successful();

    app.command(&export.import(""))
        .await
        .assert_successful()
        .assert_output_contains("No changes");

    Ok(())
}

#[laravel::test]
async fn an_export_restores_a_wiped_registry(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let source = TempConfig::with(SAMPLE);
    app.command(&source.import("--apply")).await.assert_successful();

    let export = TempConfig::missing();
    app.command(&export.export()).await.assert_successful();

    app.command(&TempConfig::with("").import("--apply --prune --yes"))
        .await
        .assert_successful();
    assert!(Resource::find_live_by_name_or_fail("posts").await.is_err());

    app.command(&export.import("--apply")).await.assert_successful();

    assert!(Resource::find_live_by_name_or_fail("posts").await.is_ok());
    assert_eq!(Field::all_live().await?.len(), 3);

    let second = TempConfig::missing();
    app.command(&second.export()).await.assert_successful();
    assert_eq!(export.read(), second.read());

    Ok(())
}

#[laravel::test]
async fn a_complete_config_survives_export_and_restore(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let source = TempConfig::with(FULL);
    app.command(&source.import("--apply")).await.assert_successful();

    let first = TempConfig::missing();
    app.command(&first.export()).await.assert_successful();

    // The export says the same thing as the file it came from.
    app.command(&first.import(""))
        .await
        .assert_successful()
        .assert_output_contains("No changes");
    app.command(&source.import(""))
        .await
        .assert_successful()
        .assert_output_contains("No changes");

    // Wipe everything and rebuild from the export alone.
    app.command(&TempConfig::with("").import("--apply --prune --yes"))
        .await
        .assert_successful();
    app.assert_database_count("_permissions", 0).await;
    assert!(Field::all_live().await?.is_empty());

    app.command(&first.import("--apply")).await.assert_successful();
    app.command(&source.import(""))
        .await
        .assert_successful()
        .assert_output_contains("No changes");

    let second = TempConfig::missing();
    app.command(&second.export()).await.assert_successful();
    assert_eq!(first.read(), second.read());

    Ok(())
}

#[laravel::test]
async fn exporting_skips_soft_deleted_rows(app: Application) -> laravel::Result<()> {
    let mut resource = Resource::factory()
        .state(|resource, _| resource.name("old_posts"))
        .create()
        .await?;
    resource.soft_delete().await?;
    Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    let export = TempConfig::missing();
    app.command(&export.export()).await.assert_successful();

    let text = export.read();
    assert!(text.contains("name = \"posts\""));
    assert!(!text.contains("old_posts"));

    Ok(())
}

#[laravel::test]
async fn exporting_never_overwrites_an_existing_file(app: Application) -> laravel::Result<()> {
    let existing = TempConfig::with("# keep me\n");

    app.command(&existing.export())
        .await
        .assert_failed()
        .assert_error_output_contains("will not be overwritten");

    assert_eq!(existing.read(), "# keep me\n");

    Ok(())
}

#[laravel::test]
async fn exporting_refuses_yaml_paths(app: Application) -> laravel::Result<()> {
    app.command("config:export --path charter.yml")
        .await
        .assert_failed()
        .assert_error_output_contains("TOML");

    Ok(())
}
