use app::actions::fields::{self, Binding, FieldInput};
use app::actions::resources::{self, NewResource};
use app::models::{LedgerEntry, Resource, Role, User};
use app::support::api::authorized::Caller;
use app::support::api::query::{ListQuery, MAX_LIMIT, MAX_OFFSET};
use app::support::authz::{ALL_FIELDS, Action};
use app::support::registry::Registry;
use app::support::tokens;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

const JSON_API: &str = "application/vnd.api+json";

struct Admin {
    resource: Resource,
    user: User,
    token: String,
}

/// A `notes` resource and an admin who may read `readable` and write every field.
async fn notes(readable: &[&str]) -> laravel::Result<Admin> {
    let resource = resources::create(NewResource {
        name: String::from("notes"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    for (name, sensitive) in [("title", false), ("body", false), ("token_value", false), ("pin", true)] {
        let field = fields::create(FieldInput {
            name: name.to_string(),
            content_type: Some(String::from("string")),
            sensitive,
            ..FieldInput::default()
        })
        .await?;
        let binding = Binding {
            sortable: name == "title",
            ..Binding::default()
        };
        fields::attach(&field, &resource, binding).await?;
    }

    let role = match Role::find_live_by_name("admin").await? {
        Some(role) => role,
        None => Role::factory().state(|role, _| role.name("admin")).create().await?,
    };
    for action in Action::all() {
        let granted = if action == Action::Read {
            readable
        } else {
            &[ALL_FIELDS]
        };
        let granted = granted.iter().map(|field| (*field).to_string()).collect();
        role.give_permission_to(&resource, action, granted, None, None, None)
            .await?;
    }

    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let token = tokens::issue(&user, "test", Some(3600)).await?.token;

    Ok(Admin { resource, user, token })
}

fn document(id: Option<&str>, attributes: Value) -> Value {
    match id {
        Some(id) => json!({ "data": { "type": "notes", "id": id, "attributes": attributes } }),
        None => json!({ "data": { "type": "notes", "attributes": attributes } }),
    }
}

async fn create(app: &Application, admin: &Admin, attributes: Value) -> String {
    let created = app
        .post("/v1/notes")
        .token(&admin.token)
        .json(document(None, attributes))
        .header("content-type", JSON_API)
        .await;
    created.assert_created();

    created.json()["data"]["id"].as_str().expect("id").to_string()
}

async fn patch(app: &Application, admin: &Admin, id: &str, attributes: Value) {
    app.patch(format!("/v1/notes/{id}"))
        .token(&admin.token)
        .json(document(Some(id), attributes))
        .header("content-type", JSON_API)
        .await
        .assert_ok();
}

async fn entries(action: &str) -> laravel::Result<Vec<LedgerEntry>> {
    LedgerEntry::query()
        .filter(LedgerEntry::action.eq(action))
        .order_by(LedgerEntry::id)
        .get()
        .await
}

async fn reject_ledger_entries() -> laravel::Result<()> {
    db::query!(
        "ALTER TABLE _ledger_entries ADD CONSTRAINT reject_records CHECK (action NOT LIKE 'record.%') NOT VALID"
    )
    .statement()
    .await?;
    Ok(())
}

async fn live_rows() -> laravel::Result<Vec<Value>> {
    db::query!("SELECT data FROM notes WHERE deleted_at IS NULL")
        .select()
        .await?
        .iter()
        .map(|row| row.try_get::<Value>("data"))
        .collect()
}

fn redacted() -> Value {
    json!({ "old": "[redacted]", "new": "[redacted]" })
}

#[laravel::test]
async fn record_writes_roll_back_when_the_ledger_entry_fails(app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    let id = create(&app, &admin, json!({ "title": "kept" })).await;
    reject_ledger_entries().await?;

    app.post("/v1/notes")
        .token(&admin.token)
        .json(document(None, json!({ "title": "lost" })))
        .header("content-type", JSON_API)
        .await
        .assert_server_error();
    app.patch(format!("/v1/notes/{id}"))
        .token(&admin.token)
        .json(document(Some(&id), json!({ "title": "lost" })))
        .header("content-type", JSON_API)
        .await
        .assert_server_error();
    app.delete(format!("/v1/notes/{id}"))
        .token(&admin.token)
        .await
        .assert_server_error();

    let console = format!("/console/resources/notes/records/{id}");
    app.post("/console/resources/notes/records")
        .acting_as(&admin.user)
        .json(json!({ "attributes": { "title": "lost" } }))
        .await
        .assert_server_error();
    app.patch(&console)
        .acting_as(&admin.user)
        .json(json!({ "attributes": { "title": "lost" } }))
        .await
        .assert_server_error();
    app.delete(&console).acting_as(&admin.user).await.assert_server_error();

    assert_eq!(live_rows().await?, [json!({ "title": "kept" })]);

    Ok(())
}

#[laravel::test]
async fn updates_record_attributes_and_changes_from_every_caller(app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    let id = create(&app, &admin, json!({ "title": "one", "body": "same" })).await;

    patch(&app, &admin, &id, json!({ "title": "two", "body": "same" })).await;
    app.patch(format!("/console/resources/notes/records/{id}"))
        .acting_as(&admin.user)
        .json(json!({ "attributes": { "title": "three" } }))
        .await
        .assert_redirect();
    app.put(format!("/v1/notes/{id}"))
        .token(&admin.token)
        .json(document(Some(&id), json!({ "title": "three" })))
        .header("content-type", JSON_API)
        .await
        .assert_ok();
    patch(&app, &admin, &id, json!({ "title": "three" })).await;

    let data = entries("record.updated")
        .await?
        .into_iter()
        .map(|entry| entry.data)
        .collect::<Vec<_>>();

    assert_eq!(
        data,
        [
            json!({
                "resource": "notes",
                "attributes": { "title": "two", "body": "same" },
                "changes": { "title": { "old": "one", "new": "two" } },
            }),
            json!({
                "resource": "notes",
                "attributes": { "title": "three" },
                "changes": { "title": { "old": "two", "new": "three" } },
            }),
            json!({
                "resource": "notes",
                "attributes": { "title": "three" },
                "changes": { "body": { "old": "same", "new": null } },
            }),
            json!({ "resource": "notes", "attributes": { "title": "three" }, "changes": {} }),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn changes_to_secret_and_sensitive_fields_are_redacted(app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    let id = create(&app, &admin, json!({ "token_value": "tok-old", "pin": "pin-old" })).await;

    patch(&app, &admin, &id, json!({ "token_value": "tok-old", "pin": "pin-old" })).await;
    patch(&app, &admin, &id, json!({ "token_value": "tok-new", "pin": "pin-new" })).await;

    let entries = entries("record.updated").await?;
    assert_eq!(entries[0].data["changes"], json!({}));
    assert_eq!(
        entries[1].data["changes"],
        json!({ "token_value": redacted(), "pin": redacted() })
    );
    assert_eq!(
        entries[1].summary(),
        "pin: changed [redacted], token_value: changed [redacted]"
    );

    let stored = live_rows().await?.remove(0);
    let ciphertext = stored["pin"].as_str().expect("ciphertext");
    for entry in &entries {
        let logged = entry.data.to_string();
        for hidden in ["tok-old", "tok-new", "pin-old", "pin-new", ciphertext] {
            assert!(!logged.contains(hidden), "{logged}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn quantity_token_names_stay_visible_in_the_ledger(app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    for name in ["max_tokens", "token_count", "tokens_per_day"] {
        let field = fields::create(FieldInput {
            name: name.to_string(),
            content_type: Some(String::from("string")),
            ..FieldInput::default()
        })
        .await?;
        fields::attach(&field, &admin.resource, Binding::default()).await?;
    }

    let id = create(
        &app,
        &admin,
        json!({
            "token_value": "tok-old",
            "max_tokens": "128",
            "token_count": "3",
            "tokens_per_day": "50",
        }),
    )
    .await;

    patch(
        &app,
        &admin,
        &id,
        json!({
            "token_value": "tok-new",
            "max_tokens": "256",
            "token_count": "4",
            "tokens_per_day": "75",
        }),
    )
    .await;

    let created = entries("record.created").await?;
    assert_eq!(created[0].data["attributes"]["token_value"], "[redacted]");
    assert_eq!(created[0].data["attributes"]["max_tokens"], "128");
    assert_eq!(created[0].data["attributes"]["token_count"], "3");
    assert_eq!(created[0].data["attributes"]["tokens_per_day"], "50");

    let updated = entries("record.updated").await?;
    assert_eq!(
        updated[0].data["changes"],
        json!({
            "token_value": redacted(),
            "max_tokens": { "old": "128", "new": "256" },
            "token_count": { "old": "3", "new": "4" },
            "tokens_per_day": { "old": "50", "new": "75" },
        })
    );
    assert_eq!(updated[0].data["attributes"]["max_tokens"], "256");
    assert_eq!(updated[0].data["attributes"]["token_count"], "4");
    assert_eq!(updated[0].data["attributes"]["tokens_per_day"], "75");
    assert!(!updated[0].data.to_string().contains("tok-new"));

    Ok(())
}

#[laravel::test]
async fn deletes_keep_the_full_snapshot_without_decrypting(app: Application) -> laravel::Result<()> {
    let admin = notes(&["title"]).await?;
    for through_console in [false, true] {
        let id = create(
            &app,
            &admin,
            json!({ "title": "gone", "body": "hidden", "pin": "1234" }),
        )
        .await;
        let uuid: Uuid = id.parse().expect("uuid");
        db::query!(
            "UPDATE notes SET data = jsonb_set(data, ARRAY['pin'], to_jsonb('not ciphertext'::text)) WHERE id = {uuid}"
        )
        .statement()
        .await?;

        if through_console {
            app.delete(format!("/console/resources/notes/records/{id}"))
                .acting_as(&admin.user)
                .await
                .assert_redirect();
        } else {
            app.delete(format!("/v1/notes/{id}"))
                .token(&admin.token)
                .await
                .assert_no_content();
        }
    }

    let logged = entries("record.deleted")
        .await?
        .into_iter()
        .map(|entry| entry.data["attributes"].clone())
        .collect::<Vec<_>>();
    let snapshot = json!({ "title": "gone", "body": "hidden", "token_value": "[redacted]", "pin": "[redacted]" });
    assert_eq!(logged, [snapshot.clone(), snapshot]);

    Ok(())
}

#[laravel::test]
async fn an_update_of_a_missing_record_is_not_recorded(app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    let id = laravel::str::uuid7().to_string();

    app.patch(format!("/v1/notes/{id}"))
        .token(&admin.token)
        .json(document(Some(&id), json!({ "title": "nobody" })))
        .header("content-type", JSON_API)
        .await
        .assert_not_found();

    assert!(entries("record.updated").await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_list_builder_validates_like_a_query_string(_app: Application) -> laravel::Result<()> {
    let admin = notes(&[ALL_FIELDS]).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resource = snapshot.enabled_resource("notes").expect("notes");
    let caller = Caller::for_user(&admin.user).await?;
    let readable = resource.grant(Action::Read, &caller.role_ids).expect("grant");
    let readable = &readable.fields;

    let mut filters = Map::new();
    filters.insert(String::from("title__in"), json!(["a", "b"]));
    let built = ListQuery::builder()
        .filters(Some(&filters))
        .expect("filters")
        .sort(String::from("-title"))
        .limit(5)
        .offset(10)
        .fields(vec![String::from("title")])
        .reveal(true)
        .build(&resource, readable)
        .expect("valid list");
    let parsed = ListQuery::parse(
        Some("title__in=a,b&_sort=-title&_limit=5&_offset=10&fields=title&reveal=true"),
        &resource,
        readable,
    )
    .expect("valid list");
    assert_eq!(format!("{built:?}"), format!("{parsed:?}"));

    for (builder, query) in [
        (
            ListQuery::builder().limit(MAX_LIMIT + 1),
            format!("_limit={}", MAX_LIMIT + 1),
        ),
        (
            ListQuery::builder().offset(MAX_OFFSET + 1),
            format!("_offset={}", MAX_OFFSET + 1),
        ),
        (
            ListQuery::builder().sort(String::from("body")),
            String::from("_sort=body"),
        ),
        (
            ListQuery::builder().fields(vec![String::from("nope")]),
            String::from("fields=nope"),
        ),
    ] {
        assert_eq!(
            builder.build(&resource, readable).expect_err("refused"),
            ListQuery::parse(Some(&query), &resource, readable).expect_err("refused"),
        );
    }

    for key in [
        "fields",
        "include",
        "_sort",
        "_limit",
        "_offset",
        "reveal",
        "reveal_sensitive",
    ] {
        let mut filters = Map::new();
        filters.insert(key.to_string(), json!(true));
        let error = ListQuery::builder().filters(Some(&filters)).expect_err("reserved");
        assert!(error.detail.contains("is not a filter"), "{}", error.detail);
    }

    resources::set_enabled(admin.resource.id, false).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    assert!(snapshot.resource("notes").is_some());
    assert!(snapshot.enabled_resource("notes").is_none());

    Ok(())
}
