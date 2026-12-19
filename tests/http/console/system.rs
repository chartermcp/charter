use app::models::Resource;
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn admin_can_inspect_ledger_and_export_validate_import_config(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    // Trigger a console write so the ledger has a console entry
    app.post("/console/resources")
        .acting_as(&admin)
        .json(json!({
            "name": "changelog",
            "enabled": true,
            "read_only": false,
            "allow_anonymous_access": false,
        }))
        .await
        .assert_redirect_to("/console/resources/changelog");

    // View ledger filtered by source=console
    let ledger_page = app
        .get("/console/ledger?source=console")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(ledger_page.page().component, "console/ledger/Index");
    ledger_page.equals("filters.source", "console");

    // View config page & download export
    let config_page = app
        .get("/console/config")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(config_page.page().component, "console/config/Show");

    let exported = app.get("/console/config/export").acting_as(&admin).await;
    exported.assert_ok();
    let body = exported.text();
    assert!(body.contains("changelog"), "{body}");

    // Validate & import a new resource via charter.toml
    let new_toml = format!(
        "{body}\n[[resources]]\nname = \"releases\"\nenabled = true\nreadOnly = false\nallowAnonymousAccess = false\n"
    );

    app.post("/console/config/validate")
        .acting_as(&admin)
        .json(json!({ "toml": new_toml, "prune": false }))
        .await
        .assert_redirect_to("/console/config");

    app.post("/console/config/import")
        .acting_as(&admin)
        .json(json!({ "toml": new_toml, "prune": false }))
        .await
        .assert_redirect_to("/console/config");

    let imported = Resource::find_live_by_name_or_fail("releases").await?;
    assert!(imported.enabled);

    Ok(())
}
