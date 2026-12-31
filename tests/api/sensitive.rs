use app::actions::config::{self, Import};
use app::actions::fields::{self, Binding, FieldInput};
use app::jobs::ProcessResource;
use app::models::{Field, LedgerEntry, Resource, Role, User};
use app::support::api::authorized::{Caller, Grant};
use app::support::authz::Action;
use app::support::registry::Registry;
use app::support::sensitive::MASK;
use app::support::tokens;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::names;

const JSON_API: &str = "application/vnd.api+json";

fn revealing() -> Application {
    app::testing::configure()
        .with_env("CHARTER_REVEAL_SECRETS", "true")
        .create()
}

struct Vault {
    resource: Resource,
    token: String,
}

async fn vault(app: &Application) -> laravel::Result<Vault> {
    vault_with(app, false).await
}

async fn vault_with(app: &Application, api_key_sensitive: bool) -> laravel::Result<Vault> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;

    let title = fields::create(FieldInput {
        name: String::from("title"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(
        &title,
        &resource,
        Binding {
            required: true,
            sortable: true,
            searchable: true,
            ..Binding::default()
        },
    )
    .await?;

    let api_key = fields::create(FieldInput {
        name: String::from("api_key"),
        content_type: Some(String::from("string")),
        sensitive: api_key_sensitive,
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&api_key, &resource, Binding::default()).await?;

    let payload = fields::create(FieldInput {
        name: String::from("payload"),
        content_type: Some(String::from("json")),
        sensitive: true,
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&payload, &resource, Binding::default()).await?;

    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let readable = names(&["title", "api_key", "payload"]);
    for action in [Action::Read, Action::Create, Action::Update, Action::Delete] {
        role.give_permission_to(&resource, action, readable.clone(), None, None, None)
            .await?;
    }

    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let token = tokens::issue(&user, "test", Some(3600)).await?.token;

    Ok(Vault { resource, token })
}

async fn create_secret(app: &Application, token: &str) -> String {
    let response = app
        .post("/v1/vaults")
        .token(token)
        .json(json!({
            "data": {
                "type": "vaults",
                "attributes": {
                    "title": "Prod",
                    "api_key": "sk_live_secret",
                    "payload": { "token": "abc" }
                }
            }
        }))
        .header("content-type", JSON_API)
        .await;
    response.assert_created();
    response.json()["data"]["id"].as_str().expect("id").to_string()
}

async fn stored_data(id: &str) -> laravel::Result<Value> {
    let id: laravel::str::Uuid = id.parse().expect("uuid");
    let row = db::query!("SELECT data FROM vaults WHERE id = {id}")
        .select_one()
        .await?
        .expect("row");
    row.try_get("data")
}

#[laravel::test]
async fn sensitive_values_are_encrypted_at_rest_and_masked_on_read(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    let data = stored_data(&id).await?;
    let stored_key = data["api_key"].as_str().expect("ciphertext");
    assert_ne!(stored_key, "sk_live_secret");
    assert_ne!(stored_key, MASK);
    assert!(
        data["payload"].as_str().is_some(),
        "json secrets are stored as ciphertext strings"
    );
    assert_eq!(data["title"], "Prod");

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json(json!({
            "data": {
                "attributes": {
                    "title": "Prod",
                    "api_key": MASK,
                    "payload": MASK
                }
            }
        }));

    app.get("/v1/vaults")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.0.attributes.api_key", MASK)
        .assert_json_path("data.0.attributes.title", "Prod");

    Ok(())
}

#[laravel::test]
async fn null_sensitive_values_stay_null(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let response = app
        .post("/v1/vaults")
        .token(&api.token)
        .json(json!({
            "data": { "type": "vaults", "attributes": { "title": "Empty", "api_key": null } }
        }))
        .header("content-type", JSON_API)
        .await;
    response.assert_created();
    let id = response.json()["data"]["id"].as_str().expect("id").to_string();

    let data = stored_data(&id).await?;
    assert!(data["api_key"].is_null());

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", Value::Null);

    Ok(())
}

#[laravel::test]
async fn reveal_is_ignored_when_the_env_var_is_off(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    app.get(format!("/v1/vaults/{id}?reveal=true"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", MASK);

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .header("X-Reveal-Secrets", "true")
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", MASK);

    Ok(())
}

#[laravel::test(app = revealing)]
async fn reveal_returns_plaintext_when_allowed(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    app.get(format!("/v1/vaults/{id}?reveal=true"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", "sk_live_secret")
        .assert_json_path("data.attributes.payload.token", "abc");

    app.get(format!("/v1/vaults/{id}?reveal_sensitive=true"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", "sk_live_secret");

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .header("X-Reveal-Secrets", "true")
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", "sk_live_secret");

    app.get("/v1/vaults?reveal=true")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.0.attributes.api_key", "sk_live_secret");

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", MASK);

    Ok(())
}

#[laravel::test(app = revealing)]
async fn reveal_still_requires_field_read_permission(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    let role = Role::factory().state(|role, _| role.name("reader")).create().await?;
    role.give_permission_to(&api.resource, Action::Read, names(&["title"]), None, None, None)
        .await?;
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let token = tokens::issue(&user, "limited", Some(3600)).await?.token;

    let response = app.get(format!("/v1/vaults/{id}?reveal=true")).token(&token).await;
    response.assert_ok();
    assert!(response.json()["data"]["attributes"].get("api_key").is_none());
    assert_eq!(response.json()["data"]["attributes"]["title"], "Prod");

    Ok(())
}

#[laravel::test]
async fn writing_the_mask_is_refused(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    app.patch(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "vaults", "id": id, "attributes": { "api_key": MASK } } }))
        .header("content-type", JSON_API)
        .await
        .assert_unprocessable();

    let data = stored_data(&id).await?;
    assert_ne!(data["api_key"], "sk_live_secret");
    assert_ne!(data["api_key"], MASK);

    Ok(())
}

#[laravel::test]
async fn omitting_a_sensitive_field_leaves_the_ciphertext_unchanged(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;
    let before = stored_data(&id).await?["api_key"].clone();

    app.patch(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "vaults", "id": id, "attributes": { "title": "Renamed" } } }))
        .header("content-type", JSON_API)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", MASK);

    app.put(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "vaults", "id": id, "attributes": { "title": "Replaced" } } }))
        .header("content-type", JSON_API)
        .await
        .assert_ok();

    assert_eq!(stored_data(&id).await?["api_key"], before);

    Ok(())
}

#[laravel::test]
async fn filters_and_sort_on_sensitive_fields_are_refused_except_null_checks(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    create_secret(&app, &api.token).await;

    app.get("/v1/vaults?api_key=sk_live_secret")
        .token(&api.token)
        .await
        .assert_status(StatusCode::BAD_REQUEST);

    app.get("/v1/vaults?_sort=api_key")
        .token(&api.token)
        .await
        .assert_status(StatusCode::BAD_REQUEST);

    app.get("/v1/vaults?api_key__is_null=true")
        .token(&api.token)
        .await
        .assert_ok();

    app.get("/v1/vaults?api_key__is_not_null=true")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1);

    Ok(())
}

#[laravel::test]
async fn unique_searchable_sortable_and_generated_from_are_refused_on_sensitive_fields(
    app: Application,
) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;
    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    let title = fields::create(FieldInput {
        name: String::from("title"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&title, &resource, Binding::default()).await?;

    let secret = fields::create(FieldInput {
        name: String::from("api_key"),
        content_type: Some(String::from("string")),
        sensitive: true,
        ..FieldInput::default()
    })
    .await?;

    for binding in [
        Binding {
            unique: true,
            ..Binding::default()
        },
        Binding {
            searchable: true,
            ..Binding::default()
        },
        Binding {
            sortable: true,
            ..Binding::default()
        },
        Binding {
            generated_from: Some(json!({ "transform": "trim", "field": "title" })),
            ..Binding::default()
        },
    ] {
        assert!(fields::attach(&secret, &resource, binding).await.is_err());
    }

    fields::attach(&secret, &resource, Binding::default()).await?;

    let slug = fields::create(FieldInput {
        name: String::from("slug"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    assert!(
        fields::attach(
            &slug,
            &resource,
            Binding {
                generated_from: Some(json!({ "transform": "slug", "field": "api_key" })),
                ..Binding::default()
            },
        )
        .await
        .is_err()
    );

    Ok(())
}

#[laravel::test]
async fn relation_fields_cannot_be_sensitive(_app: Application) -> laravel::Result<()> {
    let error = fields::create(FieldInput {
        name: String::from("owner"),
        content_type: Some(String::from("relation")),
        relations: Some(json!({ "resource": "auth_users", "type": "many-to-one" })),
        sensitive: true,
        ..FieldInput::default()
    })
    .await
    .expect_err("relation + sensitive");

    assert!(error.to_string().contains("relation fields cannot be sensitive"));

    Ok(())
}

#[laravel::test]
async fn permission_filters_cannot_name_a_sensitive_field(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let role = Role::factory().state(|role, _| role.name("auditor")).create().await?;

    let error = role
        .give_permission_to(
            &api.resource,
            Action::Read,
            names(&["title", "api_key"]),
            Some(json!([{ "field": "api_key", "operator": "eq", "value": "x" }])),
            None,
            None,
        )
        .await
        .expect_err("sensitive filter");

    assert!(error.to_string().contains("sensitive field `api_key`"));

    Ok(())
}

#[laravel::test]
async fn permission_checks_cannot_name_a_sensitive_field(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let role = Role::factory().state(|role, _| role.name("writer")).create().await?;

    let error = role
        .give_permission_to(
            &api.resource,
            Action::Create,
            names(&["title", "api_key"]),
            None,
            Some(json!([{ "field": "api_key", "operator": "eq", "value": "x" }])),
            None,
        )
        .await
        .expect_err("sensitive check");

    assert!(error.to_string().contains("sensitive field `api_key`"));

    Ok(())
}

#[laravel::test]
async fn ledger_redacts_sensitive_fields(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    let created = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("record.created"))
        .first_or_fail()
        .await?;
    assert_eq!(created.data["attributes"]["api_key"], "[redacted]");
    assert_eq!(created.data["attributes"]["payload"], "[redacted]");
    assert_eq!(created.data["attributes"]["title"], "Prod");
    let created_dump = created.data.to_string();
    assert!(!created_dump.contains("sk_live_secret"));

    app.delete(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_no_content();

    let deleted = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("record.deleted"))
        .first_or_fail()
        .await?;
    assert_eq!(deleted.data["attributes"]["api_key"], "[redacted]");
    let deleted_dump = deleted.data.to_string();
    assert!(!deleted_dump.contains("sk_live_secret"));

    Ok(())
}

#[laravel::test]
async fn flipping_sensitive_rewrites_stored_values(app: Application) -> laravel::Result<()> {
    let api = vault(&app).await?;
    let created = app
        .post("/v1/vaults")
        .token(&api.token)
        .json(json!({
            "data": { "type": "vaults", "attributes": { "title": "Prod", "api_key": "plain-secret" } }
        }))
        .header("content-type", JSON_API)
        .await;
    created.assert_created();
    let id = created.json()["data"]["id"].as_str().expect("id").to_string();
    assert_eq!(stored_data(&id).await?["api_key"], "plain-secret");

    let field = Field::find_live_by_name_or_fail("api_key").await?;
    fields::update(
        field.id,
        FieldInput {
            name: field.name.clone(),
            content_type: field.content_type.clone(),
            display_name: field.display_name.clone(),
            description: field.description.clone(),
            enum_values: field.enum_values.clone(),
            relations: field.relations.clone(),
            sensitive: true,
        },
    )
    .await?;

    let encrypted = stored_data(&id).await?;
    assert_ne!(encrypted["api_key"], "plain-secret");
    assert!(encrypted["api_key"].as_str().is_some());

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", MASK);

    fields::update(
        field.id,
        FieldInput {
            name: field.name.clone(),
            content_type: field.content_type.clone(),
            display_name: field.display_name.clone(),
            description: field.description.clone(),
            enum_values: field.enum_values.clone(),
            relations: field.relations.clone(),
            sensitive: false,
        },
    )
    .await?;

    assert_eq!(stored_data(&id).await?["api_key"], "plain-secret");

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.api_key", "plain-secret");

    Ok(())
}

#[laravel::test]
async fn config_import_accepts_sensitive_and_round_trips(_app: Application) -> laravel::Result<()> {
    let toml = r#"
[[fields]]
name = "api_key"
type = "string"
sensitive = true

[[resources]]
name = "vaults"
fields = [{ field = "api_key" }]
"#;

    Import::prepare(toml, "sensitive.toml", false).await?.apply().await?;

    let field = Field::find_live_by_name_or_fail("api_key").await?;
    assert!(field.sensitive);

    let exported = config::export().await?;
    assert!(exported.contains("sensitive = true"));

    Import::prepare(&exported, "export.toml", false).await?.apply().await?;

    Ok(())
}

#[laravel::test]
async fn config_import_refuses_sensitive_relation_and_unique_bindings(_app: Application) -> laravel::Result<()> {
    let relation = r#"
[[fields]]
name = "owner"
type = "relation"
sensitive = true
relations = { resource = "auth_users", type = "many-to-one" }
"#;
    let Err(error) = Import::prepare(relation, "relation.toml", false).await else {
        panic!("relation + sensitive should be refused");
    };
    assert!(error.to_string().contains("relation fields cannot be sensitive"));

    let unique = r#"
[[fields]]
name = "api_key"
type = "string"
sensitive = true

[[resources]]
name = "vaults"
fields = [{ field = "api_key", unique = true }]
"#;
    let Err(error) = Import::prepare(unique, "unique.toml", false).await else {
        panic!("unique on a sensitive field should be refused");
    };
    assert!(error.to_string().contains("unique is not allowed on a sensitive field"));

    let checks = r#"
[[fields]]
name = "api_key"
type = "string"
sensitive = true

[[resources]]
name = "vaults"
fields = [{ field = "api_key" }]

[[permissions]]
resourceName = "vaults"
role = "writer"
action = "create"
fields = ["api_key"]
checks = [{ field = "api_key", operator = "eq", value = "x" }]
"#;
    let Err(error) = Import::prepare(checks, "checks.toml", false).await else {
        panic!("checks on a sensitive field should be refused");
    };
    assert!(
        error
            .to_string()
            .contains("checks cannot name sensitive field `api_key`")
    );

    Ok(())
}

#[laravel::test]
async fn existing_non_sensitive_fields_are_unaffected(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    let id = create_secret(&app, &api.token).await;

    app.get(format!("/v1/vaults/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.attributes.title", "Prod");

    app.get("/v1/vaults?title=Prod")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1);

    Ok(())
}

/// MCP and console share Grant, so a default list stays masked without a reveal argument.
#[laravel::test]
async fn grant_list_without_reveal_stays_masked(app: Application) -> laravel::Result<()> {
    let api = vault_with(&app, true).await?;
    create_secret(&app, &api.token).await;

    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resource = snapshot.resource("vaults").expect("vaults");
    let user = User::query().first_or_fail().await?;
    let grant = Grant::check(resource, Action::Read, Caller::for_user(&user).await?, false).expect("grant");
    let access = grant.list(None).expect("list");
    assert!(!access.reveal);

    Ok(())
}

async fn set_sensitive(name: &str, sensitive: bool) -> laravel::Result<Field> {
    let field = Field::find_live_by_name_or_fail(name).await?;
    fields::update(
        field.id,
        FieldInput {
            name: field.name,
            content_type: field.content_type,
            sensitive,
            ..FieldInput::default()
        },
    )
    .await
}

async fn seed_vaults(count: i32) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO vaults (id, data, created_at, updated_at, deleted_at) \
         SELECT ('00000000-0000-0000-0000-' || lpad(n::text, 12, '0'))::uuid, \
         jsonb_build_object('title', 'row ' || n, 'api_key', 'key ' || n), now(), now(), \
         CASE WHEN n % 2 = 0 THEN now() END \
         FROM generate_series(1, {count}::int) AS n"
    )
    .statement()
    .await?;

    Ok(())
}

async fn count_vaults_with_plaintext() -> laravel::Result<i64> {
    let row = db::query!("SELECT count(*) AS total FROM vaults WHERE data->>'api_key' LIKE 'key %'")
        .select_one()
        .await?
        .expect("count row");
    row.try_get("total")
}

#[laravel::test]
async fn flipping_sensitive_rewrites_every_batch_including_deleted_rows(app: Application) -> laravel::Result<()> {
    vault(&app).await?;
    seed_vaults(1_200).await?;
    db::query!(
        "INSERT INTO vaults (id, data) VALUES \
         ('10000000-0000-0000-0000-000000000000', jsonb_build_object('title', 'empty', 'api_key', NULL)), \
         ('20000000-0000-0000-0000-000000000000', jsonb_build_object('title', 'missing'))"
    )
    .statement()
    .await?;

    set_sensitive("api_key", true).await?;
    assert_eq!(count_vaults_with_plaintext().await?, 0);
    assert_eq!(
        stored_data("00000000-0000-0000-0000-000000001200").await?["title"],
        "row 1200"
    );

    set_sensitive("api_key", false).await?;
    assert_eq!(count_vaults_with_plaintext().await?, 1_200);
    assert_eq!(
        stored_data("00000000-0000-0000-0000-000000001200").await?,
        json!({ "title": "row 1200", "api_key": "key 1200" })
    );
    assert_eq!(
        stored_data("10000000-0000-0000-0000-000000000000").await?,
        json!({ "title": "empty", "api_key": null })
    );
    assert_eq!(
        stored_data("20000000-0000-0000-0000-000000000000").await?,
        json!({ "title": "missing" })
    );

    Ok(())
}

#[laravel::test]
async fn a_failed_rewrite_rolls_back_the_flag_and_earlier_batches(app: Application) -> laravel::Result<()> {
    vault(&app).await?;
    seed_vaults(600).await?;
    set_sensitive("api_key", true).await?;
    db::query!(
        "INSERT INTO vaults (id, data) \
         VALUES ('ffffffff-ffff-ffff-ffff-ffffffffffff', jsonb_build_object('api_key', 'not ciphertext'))"
    )
    .statement()
    .await?;

    let error = set_sensitive("api_key", false)
        .await
        .expect_err("an undecryptable value must fail the rewrite");

    assert!(error.to_string().contains("cannot decrypt"), "{error}");
    assert!(Field::find_live_by_name_or_fail("api_key").await?.sensitive);
    assert_eq!(count_vaults_with_plaintext().await?, 0);

    Ok(())
}
