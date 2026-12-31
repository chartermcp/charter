use app::actions::fields::{self, Binding, FieldInput};
use app::models::User;
use app::support::authz::Action;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::support::{ALL, Api, posts};

async fn store(id: u128, at: &str, data: Value) -> laravel::Result<Uuid> {
    let id = Uuid::from_u128(id);
    let at = at.to_string();

    db::query!(
        "INSERT INTO posts (id, data, created_at, updated_at) \
         VALUES ({id}, {data}::jsonb, {at}::text::timestamp, {at}::text::timestamp)"
    )
    .insert()
    .await?;

    Ok(id)
}

async fn list(app: &Application, api: &Api, query: &str) -> TestResponse {
    let response = app.get(format!("/v1/posts?{query}")).token(&api.token).await;
    response.assert_ok();
    response
}

fn ids(response: &TestResponse) -> Vec<u128> {
    response.json()["data"]
        .as_array()
        .expect("data")
        .iter()
        .map(|row| row["id"].as_str().expect("id").parse::<Uuid>().expect("uuid").as_u128())
        .collect()
}

async fn create(app: &Application, api: &Api, attributes: Value) -> TestResponse {
    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": attributes } }))
        .header("content-type", "application/vnd.api+json")
        .await
}

async fn attach(api: &Api, name: &str, kind: &str, relations: Option<Value>, unique: bool) -> laravel::Result<()> {
    let field = fields::create(FieldInput {
        name: name.to_string(),
        content_type: Some(kind.to_string()),
        relations,
        ..FieldInput::default()
    })
    .await?;
    let binding = Binding {
        unique,
        ..Binding::default()
    };
    fields::attach(&field, &api.resource, binding).await?;

    Ok(())
}

async fn writer(app: &Application) -> laravel::Result<Api> {
    posts(app, &[(Action::Read, &["*"]), (Action::Create, &["*"])]).await
}

#[laravel::test]
async fn sorted_pages_keep_nulls_last_and_break_ties_by_id(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, ALL)]).await?;
    store(4, "2026-01-02 00:00:00", json!({ "title": "d" })).await?;
    store(3, "2026-01-02 00:00:00", json!({ "title": "c", "views": 5 })).await?;
    store(2, "2026-01-03 00:00:00", json!({ "title": "b", "views": 5 })).await?;
    store(1, "2026-01-04 00:00:00", json!({ "title": "a", "views": 9 })).await?;
    store(5, "2026-01-01 00:00:00", json!({ "title": "e" })).await?;

    for (query, expected) in [
        ("", vec![5, 3, 4, 2, 1]),
        ("_sort=views", vec![2, 3, 1, 4, 5]),
        ("_sort=-views", vec![1, 2, 3, 4, 5]),
        ("_sort=-views&_limit=3&_offset=1", vec![2, 3, 4]),
        ("_sort=-updated_at", vec![1, 2, 3, 4, 5]),
        ("_sort=-id&_limit=2", vec![5, 4]),
        ("views__gte=5&title__in=a,b,d&_sort=views", vec![2, 1]),
    ] {
        assert_eq!(ids(&list(&app, &api, query).await), expected, "query {query}");
    }

    Ok(())
}

#[laravel::test]
async fn an_empty_page_still_reports_the_filtered_total(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, ALL)]).await?;
    for id in 1..=3_u32 {
        store(id.into(), "2026-01-01 00:00:00", json!({ "title": "t", "views": id })).await?;
    }

    list(&app, &api, "views__gte=2&_limit=2&_offset=10")
        .await
        .assert_json(json!({ "data": [], "meta": { "total": 2, "pages": 1 } }));
    list(&app, &api, "views__gt=100")
        .await
        .assert_json(json!({ "data": [], "meta": { "total": 0 } }));

    Ok(())
}

#[laravel::test]
async fn unique_json_values_conflict_only_when_exactly_equal(app: Application) -> laravel::Result<()> {
    let api = writer(&app).await?;
    attach(&api, "tags", "json", None, true).await?;
    store(
        1,
        "2026-01-01 00:00:00",
        json!({ "title": "a", "views": 1, "tags": ["x", "y"] }),
    )
    .await?;

    create(&app, &api, json!({ "title": "b", "views": 2, "tags": ["x"] }))
        .await
        .assert_created();
    create(&app, &api, json!({ "title": "c", "views": 3, "tags": ["x", "y"] }))
        .await
        .assert_status(409);
    create(&app, &api, json!({ "title": "d", "views": 1, "tags": ["z"] }))
        .await
        .assert_status(409);

    Ok(())
}

#[laravel::test]
async fn to_many_relations_accept_duplicates_and_reject_any_missing_id(app: Application) -> laravel::Result<()> {
    let api = writer(&app).await?;
    for (name, target) in [("related", "posts"), ("members", "auth_users")] {
        let relation = json!({ "resource": target, "type": "many-to-many" });
        attach(&api, name, "relation", Some(relation), false).await?;
    }
    let first = store(1, "2026-01-01 00:00:00", json!({ "title": "a" })).await?;
    let second = store(2, "2026-01-01 00:00:00", json!({ "title": "b" })).await?;
    let deleted = store(3, "2026-01-01 00:00:00", json!({ "title": "c" })).await?;
    db::query!("UPDATE posts SET deleted_at = now() WHERE id = {deleted}")
        .update()
        .await?;
    let other = User::factory().create().await?.id;
    let me = api.user.id;

    create(
        &app,
        &api,
        json!({
            "title": "linked",
            "related": [first, second, first],
            "members": [me, other, me.to_string().to_uppercase()],
        }),
    )
    .await
    .assert_created();
    create(&app, &api, json!({ "title": "empty", "related": [], "members": [] }))
        .await
        .assert_created();

    for (field, target, ids) in [
        ("related", "posts", vec![first, first, deleted]),
        ("members", "auth_users", vec![me, me, Uuid::from_u128(99)]),
    ] {
        create(&app, &api, json!({ "title": "dangling", field: ids }))
            .await
            .assert_unprocessable()
            .assert_json(json!({ "errors": [{
                "code": "invalid_value",
                "detail": format!("`{field}` must be the id of a live {target} record"),
            }] }));
    }

    create(
        &app,
        &api,
        json!({ "title": "bad", "related": [first.to_string(), "nope"] }),
    )
    .await
    .assert_unprocessable()
    .assert_json(json!({ "errors": [{ "code": "invalid_type" }] }));

    Ok(())
}
