use app::actions::resources::{self, NewResource};
use app::models::{Field, LedgerEntry, Resource};
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn resources_index_lists_every_resource(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    resources::create(NewResource {
        name: String::from("zebra"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;
    resources::create(NewResource {
        name: String::from("articles"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    let index = app
        .get("/console/resources")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(index.page().component, "console/resources/Index");
    index
        .has_count("resources", 2)
        .equals("resources.0.name", "articles")
        .equals("resources.1.name", "zebra");

    let records = app
        .get("/console/resources/articles/records")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(records.page().component, "console/records/Index");

    let schema = app
        .get("/console/resources/articles")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(schema.page().component, "console/resources/Show");

    Ok(())
}

#[laravel::test]
async fn admin_can_create_resources_fields_bindings_and_record_console_ledger(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    // Create resource
    app.post("/console/resources")
        .acting_as(&admin)
        .json(json!({
            "name": "articles",
            "description": "Published articles",
            "enabled": true,
            "read_only": false,
            "allow_anonymous_access": false,
        }))
        .await
        .assert_redirect_to("/console/resources/articles");

    let resource = Resource::find_live_by_name_or_fail("articles").await?;
    assert_eq!(resource.description.as_deref(), Some("Published articles"));

    // Create enum field
    app.post("/console/fields")
        .acting_as(&admin)
        .json(json!({
            "name": "status",
            "field_type": "enum",
            "display_name": "Status",
            "enum_values": ["draft", "published"],
        }))
        .await
        .assert_redirect_to("/console/fields");

    let field = Field::find_live_by_name_or_fail("status").await?;

    // Attach field to resource
    app.post("/console/resources/articles/fields")
        .acting_as(&admin)
        .json(json!({
            "field_name": "status",
            "required": true,
            "sortable": true,
            "searchable": false,
            "unique": false,
            "default_value": "draft",
            "section": "Workflow",
            "position": 1,
        }))
        .await
        .assert_redirect_to("/console/resources/articles");

    // Create and attach a second field with an earlier position
    app.post("/console/fields")
        .acting_as(&admin)
        .json(json!({
            "name": "headline",
            "field_type": "string",
            "display_name": "Headline",
        }))
        .await
        .assert_redirect_to("/console/fields");

    app.post("/console/resources/articles/fields")
        .acting_as(&admin)
        .json(json!({
            "field_name": "headline",
            "required": true,
            "sortable": false,
            "searchable": true,
            "unique": false,
            "section": "Content",
            "position": 0,
        }))
        .await
        .assert_redirect_to("/console/resources/articles");

    // View schema page (ordered by position: headline @ 0, status @ 1)
    let page = app
        .get("/console/resources/articles")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();

    assert_eq!(page.page().component, "console/resources/Show");
    page.has_count("bindings", 2)
        .equals("bindings.0.name", "headline")
        .equals("bindings.0.section", "Content")
        .equals("bindings.0.position", 0)
        .equals("bindings.1.name", "status")
        .equals("bindings.1.required", true)
        .equals("bindings.1.defaultValue", "draft")
        .equals("bindings.1.section", "Workflow")
        .equals("bindings.1.position", 1);

    // Reorder fields via layout endpoint
    app.patch("/console/resources/articles/layout")
        .acting_as(&admin)
        .json(json!({
            "fields": [
                { "field_name": "status", "section": "Triage", "position": 0 },
                { "field_name": "headline", "section": "Content", "position": 1 },
            ],
        }))
        .await
        .assert_redirect_to("/console/resources/articles");

    let reordered_page = app
        .get("/console/resources/articles")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    reordered_page
        .equals("bindings.0.name", "status")
        .equals("bindings.0.section", "Triage")
        .equals("bindings.0.position", 0)
        .equals("bindings.1.name", "headline")
        .equals("bindings.1.section", "Content")
        .equals("bindings.1.position", 1);

    // Update shared display name & binding rules
    app.patch("/console/resources/articles/fields/status")
        .acting_as(&admin)
        .json(json!({
            "display_name": "Article Status",
            "enum_values": ["draft", "review", "published"],
            "required": false,
            "sortable": true,
            "searchable": true,
            "unique": false,
            "default_value": "review",
            "section": "Publishing",
            "position": 0,
        }))
        .await
        .assert_redirect_to("/console/resources/articles");

    let reloaded_field = Field::find_live_or_fail(field.id).await?;
    assert_eq!(reloaded_field.display_name.as_deref(), Some("Article Status"));

    // Update resource settings
    app.patch("/console/resources/articles")
        .acting_as(&admin)
        .json(json!({
            "description": "Updated description",
            "enabled": true,
            "read_only": true,
            "allow_anonymous_access": false,
        }))
        .await
        .assert_redirect_to("/console/resources/articles/settings");

    let reloaded_resource = Resource::find_live_or_fail(resource.id).await?;
    assert!(reloaded_resource.read_only);

    let settings_page = app
        .get("/console/resources/articles/settings")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(settings_page.page().component, "console/resources/Settings");
    settings_page
        .equals("resource.readOnly", true)
        .equals("fieldCount", 2)
        .equals("docsEnabled", true);

    // Detach field & soft-delete resource
    app.delete("/console/resources/articles/fields/status")
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/resources/articles");

    app.delete("/console/resources/articles")
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console");

    // Verify ledger captured console source and acting admin
    let entries = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("resource.created"))
        .get()
        .await?;
    let console_entry = entries
        .iter()
        .find(|entry| entry.source() == "console" && entry.actor_label() == admin.email);
    assert!(
        console_entry.is_some(),
        "expected console ledger entry for resource.created"
    );

    Ok(())
}
