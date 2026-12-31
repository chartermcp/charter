use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{Field, LedgerEntry, Resource, Role, User};
use app::support::authz::{ALL_FIELDS, Action};
use app::support::sensitive::MASK;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use super::create_admin;

fn revealing() -> Application {
    app::testing::configure()
        .with_env("CHARTER_REVEAL_SECRETS", "true")
        .create()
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

async fn vault() -> laravel::Result<Resource> {
    resources::create(NewResource {
        name: String::from("vaults"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
}

async fn attach_titled_secret(resource: &Resource) -> laravel::Result<()> {
    let title = fields::create(FieldInput {
        name: String::from("title"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(
        &title,
        resource,
        Binding {
            required: true,
            searchable: true,
            sortable: true,
            ..Binding::default()
        },
    )
    .await?;

    let api_key = fields::create(FieldInput {
        name: String::from("api_key"),
        content_type: Some(String::from("string")),
        sensitive: true,
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&api_key, resource, Binding::default()).await
}

async fn stored_data(id: &str) -> laravel::Result<Value> {
    let id: laravel::str::Uuid = id.parse().expect("uuid");
    let row = db::query!("SELECT data FROM vaults WHERE id = {id}")
        .select_one()
        .await?
        .expect("row");
    row.try_get("data")
}

async fn create_secret(app: &Application, admin: &User) -> laravel::Result<String> {
    let created = app
        .post("/console/resources/vaults/records")
        .acting_as(admin)
        .json(json!({
            "attributes": {
                "title": "Prod",
                "api_key": "sk_live_secret",
            }
        }))
        .await;
    created.assert_redirect();
    Ok(created
        .header("location")
        .expect("redirect location")
        .rsplit('/')
        .next()
        .expect("record id")
        .to_string())
}

#[laravel::test]
async fn console_field_library_can_mark_a_non_relation_field_sensitive(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.post("/console/fields")
        .acting_as(&admin)
        .json(json!({
            "name": "api_key",
            "field_type": "string",
            "display_name": "API key",
            "sensitive": true,
        }))
        .await
        .assert_redirect_to("/console/fields");

    let field = Field::find_live_by_name_or_fail("api_key").await?;
    assert!(field.sensitive);

    app.get("/console/fields")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("fields.0.name", "api_key")
        .equals("fields.0.sensitive", true);

    app.patch(format!("/console/fields/{}", field.id))
        .acting_as(&admin)
        .json(json!({
            "name": "api_key",
            "field_type": "string",
            "display_name": "API key",
            "sensitive": false,
        }))
        .await
        .assert_redirect_to("/console/fields");

    let field = Field::find_live_or_fail(field.id).await?;
    assert!(!field.sensitive);

    Ok(())
}

#[laravel::test]
async fn console_refuses_sensitive_relation_fields(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    vault().await?;

    app.post("/console/fields")
        .acting_as(&admin)
        .json(json!({
            "name": "owner",
            "field_type": "relation",
            "relation_resource": "vaults",
            "relation_type": "many-to-one",
            "relation_on_delete": "restrict",
            "sensitive": true,
        }))
        .await
        .assert_invalid(&["name"]);

    assert!(Field::query().filter(Field::name.eq("owner")).first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn resource_schema_exposes_sensitive_and_refuses_index_flags(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let resource = vault().await?;
    attach_titled_secret(&resource).await?;

    app.get("/console/resources/vaults")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("bindings.0.name", "api_key")
        .equals("bindings.0.sensitive", true)
        .equals("bindings.1.name", "title")
        .equals("bindings.1.sensitive", false);

    app.patch("/console/resources/vaults/fields/api_key")
        .acting_as(&admin)
        .json(json!({
            "required": false,
            "sortable": true,
            "searchable": true,
            "unique": true,
        }))
        .await
        .assert_invalid(&["default_value"]);

    let extra = fields::create(FieldInput {
        name: String::from("token"),
        content_type: Some(String::from("string")),
        sensitive: true,
        ..FieldInput::default()
    })
    .await?;

    app.post("/console/resources/vaults/fields")
        .acting_as(&admin)
        .json(json!({
            "field_name": extra.name,
            "unique": true,
        }))
        .await
        .assert_invalid(&["field_name"]);

    Ok(())
}

#[laravel::test]
async fn console_record_reads_mask_sensitive_values_by_default(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = vault().await?;
    attach_titled_secret(&resource).await?;
    grant_all(&admin_role, &resource).await?;
    let id = create_secret(&app, &admin).await?;

    let stored = stored_data(&id).await?;
    assert_ne!(stored["api_key"], "sk_live_secret");
    assert_ne!(stored["api_key"], MASK);
    assert_eq!(stored["title"], "Prod");

    app.get("/console/resources/vaults/records")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("records.0.attributes.title", "Prod")
        .equals("records.0.attributes.api_key", MASK)
        .equals("fields.0.sensitive", true)
        .equals("revealed", false)
        .equals("revealAllowed", false)
        .equals("console.revealSecrets", false);

    app.get(format!("/console/resources/vaults/records/{id}"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.title", "Prod")
        .equals("record.attributes.api_key", MASK)
        .equals("revealed", false)
        .equals("revealAllowed", false);

    app.get(format!("/console/resources/vaults/records/{id}?reveal=true"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.api_key", MASK)
        .equals("revealed", false);

    Ok(())
}

#[laravel::test(app = revealing)]
async fn console_reveal_returns_plaintext_when_the_env_allows_it(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = vault().await?;
    attach_titled_secret(&resource).await?;
    grant_all(&admin_role, &resource).await?;
    let id = create_secret(&app, &admin).await?;

    app.get("/console/resources/vaults/records")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("records.0.attributes.api_key", MASK)
        .equals("revealAllowed", true)
        .equals("console.revealSecrets", true)
        .equals("revealed", false);

    app.get("/console/resources/vaults/records?reveal=true")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("records.0.attributes.api_key", "sk_live_secret")
        .equals("records.0.attributes.title", "Prod")
        .equals("revealed", true);

    app.get(format!("/console/resources/vaults/records/{id}"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.api_key", MASK)
        .equals("revealed", false);

    app.get(format!("/console/resources/vaults/records/{id}?reveal=true"))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.api_key", "sk_live_secret")
        .equals("record.attributes.title", "Prod")
        .equals("revealed", true)
        .equals("revealAllowed", true);

    Ok(())
}

#[laravel::test]
async fn saving_a_record_without_changing_a_sensitive_field_keeps_the_ciphertext(
    app: Application,
) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = vault().await?;
    attach_titled_secret(&resource).await?;
    grant_all(&admin_role, &resource).await?;
    let id = create_secret(&app, &admin).await?;
    let before = stored_data(&id).await?["api_key"].clone();
    let location = format!("/console/resources/vaults/records/{id}");

    app.patch(&location)
        .acting_as(&admin)
        .json(json!({ "attributes": { "title": "Renamed" } }))
        .await
        .assert_redirect_to(&location);

    let after = stored_data(&id).await?;
    assert_eq!(after["api_key"], before);
    assert_eq!(after["title"], "Renamed");

    app.patch(&location)
        .acting_as(&admin)
        .json(json!({ "attributes": { "api_key": MASK, "title": "Masked" } }))
        .await
        .assert_invalid(&["record"]);

    let unchanged = stored_data(&id).await?;
    assert_eq!(unchanged["api_key"], before);
    assert_eq!(unchanged["title"], "Renamed");

    app.get(&location)
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.title", "Renamed")
        .equals("record.attributes.api_key", MASK);

    Ok(())
}

#[laravel::test]
async fn console_sort_on_a_sensitive_field_is_refused(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = vault().await?;
    attach_titled_secret(&resource).await?;
    grant_all(&admin_role, &resource).await?;
    create_secret(&app, &admin).await?;

    app.get("/console/resources/vaults/records?sort=api_key")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("records", json!([]))
        .has("queryError");

    app.get("/console/resources/vaults/records?sort=title")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("records.0.attributes.title", "Prod")
        .equals("records.0.attributes.api_key", MASK)
        .equals("queryError", Value::Null);

    Ok(())
}

#[laravel::test]
async fn console_updates_keep_api_key_values_out_of_the_ledger(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let resource = vault().await?;
    for name in ["title", "api_key"] {
        let field = fields::create(FieldInput {
            name: String::from(name),
            content_type: Some(String::from("string")),
            ..FieldInput::default()
        })
        .await?;
        fields::attach(&field, &resource, Binding::default()).await?;
    }
    grant_all(&admin_role, &resource).await?;
    let id = create_secret(&app, &admin).await?;
    let location = format!("/console/resources/vaults/records/{id}");

    app.patch(&location)
        .acting_as(&admin)
        .json(json!({ "attributes": { "title": "Renamed", "api_key": "sk_live_rotated" } }))
        .await
        .assert_redirect_to(&location);

    assert_eq!(stored_data(&id).await?["api_key"], "sk_live_rotated");
    let entry = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("record.updated"))
        .first_or_fail()
        .await?;
    let logged = entry.data.to_string();
    assert!(logged.contains("Renamed"), "{logged}");
    assert!(!logged.contains("sk_live"), "{logged}");
    assert_eq!(
        entry.data["changes"]["api_key"],
        json!({ "old": "[redacted]", "new": "[redacted]" })
    );

    Ok(())
}
