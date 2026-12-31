use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{LedgerEntry, Resource, Role};
use app::support::authz::{ALL_FIELDS, Action};
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::Value;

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

async fn grant_all(role: &Role, resource: &Resource) -> laravel::Result<()> {
    for action in Action::all() {
        permissions::grant(
            role,
            resource,
            action,
            Rules {
                fields: vec![ALL_FIELDS.to_string()],
                ..Rules::default()
            },
        )
        .await?;
    }

    Ok(())
}

async fn named_resource(name: &str) -> laravel::Result<Resource> {
    resources::create(NewResource {
        name: name.to_string(),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
}

async fn attach_field(
    resource: &Resource,
    name: &str,
    content_type: &str,
    binding: Binding,
    enum_values: Option<Value>,
) -> laravel::Result<()> {
    let field = fields::create(FieldInput {
        name: name.to_string(),
        content_type: Some(content_type.to_string()),
        enum_values,
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&field, resource, binding).await
}

async fn insert_row(table: &str, data: Value) -> laravel::Result<Uuid> {
    let id = Uuid::new_v4();

    db::table(table)
        .insert(db::values! {
            id: id,
            data: db::Value::json(data),
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
        .await?;

    Ok(id)
}

#[laravel::test]
async fn customers_search_matches_searchable_name_without_querying_country(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("customers").await?;
    attach_field(
        &resource,
        "full_name",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    attach_field(&resource, "country_code", "string", Binding::default(), None).await?;
    grant_all(&admin_role, &resource).await?;
    insert_row(
        "customers",
        json!({ "full_name": "Aisha Rahman", "country_code": "US" }),
    )
    .await?;
    insert_row("customers", json!({ "full_name": "Ben Cole", "country_code": "GB" })).await?;

    app.get("/console/resources/customers/records?search=Aisha")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("records.0.attributes.full_name", "Aisha Rahman")
        .equals("queryError", Value::Null)
        .equals("pagination.total", 1);

    Ok(())
}

#[laravel::test]
async fn products_search_matches_name_when_sku_is_also_searchable(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("products").await?;
    attach_field(
        &resource,
        "name",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    attach_field(
        &resource,
        "sku",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    grant_all(&admin_role, &resource).await?;
    insert_row("products", json!({ "name": "Nimbus Chair", "sku": "HOM-2201" })).await?;
    insert_row("products", json!({ "name": "Desk Lamp", "sku": "HOM-1180" })).await?;

    app.get("/console/resources/products/records?search=Nimbus")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("records.0.attributes.name", "Nimbus Chair")
        .equals("queryError", Value::Null);

    Ok(())
}

#[laravel::test]
async fn console_search_matches_any_searchable_field(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("people").await?;
    attach_field(
        &resource,
        "full_name",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    attach_field(
        &resource,
        "email",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    grant_all(&admin_role, &resource).await?;
    insert_row(
        "people",
        json!({ "full_name": "Aisha Rahman", "email": "aisha@example.com" }),
    )
    .await?;
    insert_row("people", json!({ "full_name": "Ben Cole", "email": "ben@example.com" })).await?;

    app.get("/console/resources/people/records?search=example.com")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 2)
        .equals("queryError", Value::Null);

    app.get("/console/resources/people/records?search=aisha@example.com")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("records.0.attributes.full_name", "Aisha Rahman");

    Ok(())
}

#[laravel::test]
async fn search_is_a_noop_when_no_field_is_searchable(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("places").await?;
    attach_field(&resource, "country_code", "string", Binding::default(), None).await?;
    grant_all(&admin_role, &resource).await?;
    insert_row("places", json!({ "country_code": "US" })).await?;

    app.get("/console/resources/places/records?search=Aisha")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("queryError", Value::Null)
        .equals("pagination.total", 1);

    Ok(())
}

#[laravel::test]
async fn enum_pickers_offer_writable_values_and_keep_the_stored_value(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("posts").await?;
    attach_field(
        &resource,
        "status",
        "enum",
        Binding {
            validations: Some(json!({ "one_of": ["draft", "published"] })),
            ..Binding::default()
        },
        Some(json!(["draft", "published", "archived"])),
    )
    .await?;
    grant_all(&admin_role, &resource).await?;

    let create_page = app
        .get("/console/resources/posts/records/create")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    create_page.equals("fields.0.enumValues", json!(["draft", "published"]));

    let id = insert_row("posts", json!({ "status": "archived" })).await?;
    app.get(format!("/console/resources/posts/records/{id}"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("fields.0.enumValues", json!(["draft", "published", "archived"]));

    Ok(())
}

#[laravel::test]
async fn a_page_past_the_end_shows_the_last_page_of_records(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("notes").await?;
    attach_field(
        &resource,
        "title",
        "string",
        Binding {
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    grant_all(&admin_role, &resource).await?;

    for index in 0..30 {
        insert_row("notes", json!({ "title": format!("Note {index}") })).await?;
    }

    app.get("/console/resources/notes/records?page=999")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 5)
        .equals("pagination.page", 2)
        .equals("pagination.total", 30)
        .equals("pagination.lastPage", 2)
        .equals("queryError", Value::Null);

    app.get("/console/resources/notes/records?page=9999")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 5)
        .equals("pagination.page", 2)
        .equals("pagination.total", 30)
        .equals("queryError", Value::Null);

    Ok(())
}

#[laravel::test]
async fn console_record_writes_append_ledger_rows(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = named_resource("notes").await?;
    attach_field(
        &resource,
        "title",
        "string",
        Binding {
            required: true,
            searchable: true,
            ..Binding::default()
        },
        None,
    )
    .await?;
    grant_all(&admin_role, &resource).await?;

    let created = app
        .post("/console/resources/notes/records")
        .acting_as(&admin)
        .json(json!({ "attributes": { "title": "Launch checklist" } }))
        .await;
    created.assert_redirect();
    let location = created.header("location").expect("redirect location").to_string();
    let id = location.rsplit('/').next().expect("record id").to_string();

    let created_entry = only_ledger("record.created").await?;
    assert_eq!(created_entry.object.as_ref().unwrap()["type"], "record");
    assert_eq!(created_entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(created_entry.object.as_ref().unwrap()["label"], "notes");
    assert_eq!(created_entry.scope.as_ref().unwrap()["record_id"], id);
    assert_eq!(created_entry.scope.as_ref().unwrap()["resource"], "notes");
    assert_eq!(
        created_entry.scope.as_ref().unwrap()["resource_id"],
        resource.id.to_string()
    );
    assert_eq!(created_entry.data["resource"], "notes");
    assert_eq!(created_entry.data["attributes"]["title"], "Launch checklist");
    assert_eq!(created_entry.context["source"], "console");

    app.patch(&location)
        .acting_as(&admin)
        .json(json!({ "attributes": { "title": "Launch checklist v2" } }))
        .await
        .assert_redirect_to(&location);

    let updated_entry = only_ledger("record.updated").await?;
    assert_eq!(updated_entry.object.as_ref().unwrap()["type"], "record");
    assert_eq!(updated_entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(updated_entry.object.as_ref().unwrap()["label"], "notes");
    assert_eq!(updated_entry.scope.as_ref().unwrap()["record_id"], id);
    assert_eq!(updated_entry.scope.as_ref().unwrap()["resource"], "notes");
    assert_eq!(
        updated_entry.scope.as_ref().unwrap()["resource_id"],
        resource.id.to_string()
    );
    assert_eq!(updated_entry.data["resource"], "notes");
    assert_eq!(
        updated_entry.data["attributes"],
        json!({ "title": "Launch checklist v2" })
    );
    assert_eq!(
        updated_entry.data["changes"]["title"],
        json!({ "old": "Launch checklist", "new": "Launch checklist v2" })
    );

    app.delete(&location).acting_as(&admin).await.assert_redirect();

    let deleted_entry = only_ledger("record.deleted").await?;
    assert_eq!(deleted_entry.object.as_ref().unwrap()["type"], "record");
    assert_eq!(deleted_entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(deleted_entry.object.as_ref().unwrap()["label"], "notes");
    assert_eq!(deleted_entry.scope.as_ref().unwrap()["record_id"], id);
    assert_eq!(deleted_entry.scope.as_ref().unwrap()["resource"], "notes");
    assert_eq!(
        deleted_entry.scope.as_ref().unwrap()["resource_id"],
        resource.id.to_string()
    );
    assert_eq!(deleted_entry.data["resource"], "notes");
    assert_eq!(deleted_entry.data["attributes"]["title"], "Launch checklist v2");

    Ok(())
}

async fn only_ledger(action: &str) -> laravel::Result<LedgerEntry> {
    let mut entries = LedgerEntry::query()
        .filter(LedgerEntry::action.eq(action))
        .get()
        .await?;
    assert_eq!(entries.len(), 1, "expected exactly one `{action}` entry");
    Ok(entries.remove(0))
}
