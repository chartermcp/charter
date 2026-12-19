use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::support::authz::{ALL_FIELDS, Action};
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn admin_can_create_list_edit_and_soft_delete_records(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;

    let resource = resources::create(NewResource {
        name: String::from("notes"),
        enabled: true,
        description: Some(String::from("Team notes")),
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    let title = fields::create(FieldInput {
        name: String::from("title"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    let status = fields::create(FieldInput {
        name: String::from("status"),
        content_type: Some(String::from("enum")),
        enum_values: Some(json!(["draft", "published"])),
        ..FieldInput::default()
    })
    .await?;
    let featured = fields::create(FieldInput {
        name: String::from("featured"),
        content_type: Some(String::from("boolean")),
        ..FieldInput::default()
    })
    .await?;
    let priority = fields::create(FieldInput {
        name: String::from("priority"),
        content_type: Some(String::from("number")),
        ..FieldInput::default()
    })
    .await?;
    let meta = fields::create(FieldInput {
        name: String::from("meta"),
        content_type: Some(String::from("json")),
        ..FieldInput::default()
    })
    .await?;

    fields::attach(
        &title,
        &resource,
        Binding {
            required: true,
            searchable: true,
            sortable: true,
            ..Binding::default()
        },
    )
    .await?;
    fields::attach(&status, &resource, Binding::default()).await?;
    fields::attach(&featured, &resource, Binding::default()).await?;
    fields::attach(&priority, &resource, Binding::default()).await?;
    fields::attach(&meta, &resource, Binding::default()).await?;

    for action in Action::all() {
        permissions::grant(
            &admin_role,
            &resource,
            action,
            Rules {
                fields: vec![ALL_FIELDS.to_string()],
                ..Rules::default()
            },
        )
        .await?;
    }

    // Create record
    let create_response = app
        .post("/console/resources/notes/records")
        .acting_as(&admin)
        .json(json!({
            "attributes": {
                "title": "Launch checklist",
                "status": "draft",
                "featured": true,
                "priority": 42,
                "meta": { "team": "core" },
            }
        }))
        .await;

    create_response.assert_redirect();
    let location = create_response
        .header("location")
        .expect("redirect location")
        .to_string();
    assert!(location.starts_with("/console/resources/notes/records/"), "{location}");

    // List records
    let index_page = app
        .get("/console/resources/notes/records")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();

    assert_eq!(index_page.page().component, "console/records/Index");
    index_page
        .has_count("records", 1)
        .equals("records.0.attributes.title", "Launch checklist");

    // Open edit page
    let edit_page = app.get(&location).acting_as(&admin).await.assert_ok().assert_inertia();
    assert_eq!(edit_page.page().component, "console/records/Edit");
    edit_page.equals("record.attributes.priority", 42);

    // Update record
    app.patch(&location)
        .acting_as(&admin)
        .json(json!({
            "attributes": {
                "title": "Launch checklist v2",
                "status": "published",
            }
        }))
        .await
        .assert_redirect_to(&location);

    let updated_page = app.get(&location).acting_as(&admin).await.assert_ok().assert_inertia();
    updated_page
        .equals("record.attributes.title", "Launch checklist v2")
        .equals("record.attributes.status", "published");

    // Soft-delete record
    app.delete(&location)
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/resources/notes/records");

    let after_delete = app
        .get("/console/resources/notes/records")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    after_delete.has_count("records", 0);

    Ok(())
}
