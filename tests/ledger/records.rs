use app::jobs::ProcessResource;
use app::models::{Field, LedgerEntry, Resource, ResourceField, Role, User};
use app::support::authz::Action;
use app::support::tokens;
use laravel::model::joined;
use laravel::testing::prelude::*;
use serde_json::json;

const JSON_API: &str = "application/vnd.api+json";

struct Api {
    user: User,
    token: String,
}

async fn posts(app: &Application) -> laravel::Result<Api> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    let views = Field::factory()
        .state(|field, _| field.name("views").field_type("number"))
        .create()
        .await?;

    for (field, required) in [(&title, true), (&views, false)] {
        resource
            .fields()
            .attach((
                field,
                joined!(ResourceField {
                    required,
                    sortable: true,
                    searchable: field.name == "title",
                    unique: false,
                    default_value: None,
                    validations: None,
                    generated_from: None,
                    section: None,
                    position: None,
                }),
            ))
            .await?;
    }

    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    for action in Action::all() {
        role.give_permission_to(
            &resource,
            action,
            vec!["title".into(), "views".into()],
            None,
            None,
            None,
        )
        .await?;
    }

    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let token = tokens::issue(&user, "test", Some(3600)).await?.token;

    Ok(Api { user, token })
}

async fn entries(action: &str) -> laravel::Result<Vec<LedgerEntry>> {
    LedgerEntry::query().filter(LedgerEntry::action.eq(action)).get().await
}

async fn only_entry(action: &str) -> laravel::Result<LedgerEntry> {
    let mut entries = entries(action).await?;

    assert_eq!(entries.len(), 1, "expected exactly one `{action}` entry");

    Ok(entries.remove(0))
}

#[laravel::test]
async fn creating_a_record_over_the_api_appends_a_ledger_row(app: Application) -> laravel::Result<()> {
    let api = posts(&app).await?;

    let response = app
        .post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "views": 3 } } }))
        .header("content-type", JSON_API)
        .await;
    response.assert_created();
    let id = response.json()["data"]["id"].as_str().expect("id").to_string();

    let entry = only_entry("record.created").await?;
    assert_eq!(entry.context["source"], "api");
    assert_eq!(entry.object.as_ref().unwrap()["type"], "record");
    assert_eq!(entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(entry.object.as_ref().unwrap()["label"], "posts");
    assert_eq!(entry.scope.as_ref().unwrap()["resource"], "posts");
    assert_eq!(entry.scope.as_ref().unwrap()["record_id"], id);
    assert_eq!(entry.data["resource"], "posts");
    assert_eq!(entry.data["attributes"]["title"], "Hello");
    assert_eq!(entry.data["attributes"]["views"], 3);
    assert_eq!(entry.subject.as_ref().unwrap()["id"], api.user.id.to_string());

    Ok(())
}

#[laravel::test]
async fn updating_a_record_over_the_api_appends_a_ledger_row(app: Application) -> laravel::Result<()> {
    let api = posts(&app).await?;
    let created = app
        .post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "views": 3 } } }))
        .header("content-type", JSON_API)
        .await;
    created.assert_created();
    let id = created.json()["data"]["id"].as_str().expect("id").to_string();

    app.patch(format!("/v1/posts/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "views": 4 } } }))
        .header("content-type", JSON_API)
        .await
        .assert_ok();

    let entry = only_entry("record.updated").await?;
    assert_eq!(entry.context["source"], "api");
    assert_eq!(entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(entry.data["attributes"]["views"], 4);
    assert_eq!(entry.subject.as_ref().unwrap()["id"], api.user.id.to_string());

    Ok(())
}

#[laravel::test]
async fn deleting_a_record_over_the_api_appends_a_ledger_row(app: Application) -> laravel::Result<()> {
    let api = posts(&app).await?;
    let created = app
        .post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "views": 3 } } }))
        .header("content-type", JSON_API)
        .await;
    created.assert_created();
    let id = created.json()["data"]["id"].as_str().expect("id").to_string();

    app.delete(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_no_content();

    let entry = only_entry("record.deleted").await?;
    assert_eq!(entry.context["source"], "api");
    assert_eq!(entry.object.as_ref().unwrap()["id"], id);
    assert_eq!(entry.data["resource"], "posts");
    assert_eq!(entry.data["attributes"]["title"], "Hello");
    assert_eq!(entry.subject.as_ref().unwrap()["id"], api.user.id.to_string());

    Ok(())
}

#[laravel::test]
async fn a_rejected_api_write_does_not_append_a_ledger_row(app: Application) -> laravel::Result<()> {
    let api = posts(&app).await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "views": 3 } } }))
        .header("content-type", JSON_API)
        .await
        .assert_unprocessable();

    assert!(entries("record.created").await?.is_empty());
    assert!(entries("record.updated").await?.is_empty());
    assert!(entries("record.deleted").await?.is_empty());

    Ok(())
}
