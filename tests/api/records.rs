use app::support::authz::Action;
use laravel::testing::prelude::*;

use crate::support::{ALL, posts};

fn everything() -> Vec<(Action, &'static [&'static str])> {
    vec![
        (Action::Read, ALL),
        (Action::Create, ALL),
        (Action::Update, ALL),
        (Action::Delete, ALL),
    ]
}

async fn create(app: &Application, token: &str, body: serde_json::Value) -> String {
    let response = app
        .post("/v1/posts")
        .token(token)
        .json(json!({ "data": { "type": "posts", "attributes": body } }))
        .await;

    response.assert_created();
    response.json()["data"]["id"].as_str().expect("id").to_string()
}

#[laravel::test]
async fn a_record_goes_through_the_whole_lifecycle(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    let id = create(
        &app,
        &api.token,
        json!({ "title": "Hello", "views": 3, "published": false }),
    )
    .await;

    app.get(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Hello", "views": 3 } } }));

    app.patch(format!("/v1/posts/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "views": 4 } } }))
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "attributes": { "title": "Hello", "views": 4 } } }));

    app.put(format!("/v1/posts/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Replaced" } } }))
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "attributes": { "title": "Replaced", "views": null } } }));

    app.get("/v1/posts")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("meta.total", 1);

    app.delete(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_no_content();
    app.get(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_not_found();
    app.delete(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn requests_without_a_valid_token_are_unauthenticated(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    app.get("/v1/posts")
        .await
        .assert_unauthorized()
        .assert_json(json!({ "errors": [{ "status": "401", "code": "unauthenticated" }] }));

    app.get("/v1/posts").token("garbage").await.assert_unauthorized();

    let issued = app::support::tokens::issue(&api.user, "gone", 3600).await?;
    app.get("/v1/posts").token(&issued.token).await.assert_ok();

    app::support::tokens::revoke(issued.record.id).await?;
    app.get("/v1/posts").token(&issued.token).await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn a_role_without_the_action_gets_an_explicit_forbidden(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, ALL)]).await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x" } } }))
        .await
        .assert_forbidden()
        .assert_json(json!({ "errors": [{
            "status": "403",
            "code": "forbidden",
            "title": "Forbidden",
            "detail": "creating posts records is not allowed for your role",
        }] }));

    app.delete(format!("/v1/posts/{}", app::models::User::factory().create().await?.id))
        .token(&api.token)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn unknown_disabled_and_malformed_targets_are_not_found(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    app.get("/v1/nothing").token(&api.token).await.assert_not_found();
    app.get("/v1/posts/not-a-uuid")
        .token(&api.token)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn an_all_fields_grant_allows_every_field_on_the_resource(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[]).await?;

    for action in [Action::Read, Action::Create] {
        api.role
            .give_permission_to(&api.resource, action, vec!["*".to_string()], None, None, None)
            .await?;
    }

    app::support::registry::invalidate().await?;

    app.get("/v1/posts?fields=body,views")
        .token(&api.token)
        .await
        .assert_ok();

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "body": "secret", "views": 4 } } }))
        .await
        .assert_created()
        .assert_json(json!({ "data": { "attributes": { "title": "Hello", "body": "secret", "views": 4 } } }));

    Ok(())
}

#[laravel::test]
async fn fields_outside_the_role_are_refused_when_reading_and_writing(app: Application) -> laravel::Result<()> {
    let api = posts(
        &app,
        &[(Action::Read, &["title"]), (Action::Create, &["title", "body"])],
    )
    .await?;

    app.get("/v1/posts?fields=body")
        .token(&api.token)
        .await
        .assert_forbidden()
        .assert_json(json!({ "errors": [{ "code": "forbidden" }] }));

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x", "views": 9 } } }))
        .await
        .assert_forbidden();

    // the response of a write never exposes fields the role cannot read
    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x", "body": "secret" } } }))
        .await
        .assert_created()
        .assert_json_missing_path("data.attributes.body");

    Ok(())
}

#[laravel::test]
async fn invalid_bodies_report_problems_with_a_pointer(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x", "nope": 1 } } }))
        .await
        .assert_unprocessable()
        .assert_json(
            json!({ "errors": [{ "code": "unknown_field", "source": { "pointer": "/data/attributes/nope" } }] }),
        );

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "views": "many" } } }))
        .await
        .assert_unprocessable()
        .assert_json_count_at("errors", 2);

    app.post("/v1/posts")
        .token(&api.token)
        .header("content-type", "application/vnd.api+json")
        .body("{not json")
        .await
        .assert_bad_request();

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "comments", "attributes": { "title": "x" } } }))
        .await
        .assert_status(409);

    Ok(())
}

#[laravel::test]
async fn read_only_resources_refuse_writes(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    let mut resource = api.resource.clone();
    laravel::model::update!(resource { read_only: true }).await?;
    app::support::registry::invalidate().await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x" } } }))
        .await
        .assert_forbidden();
    app.get("/v1/posts").token(&api.token).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn unique_fields_conflict_with_an_explicit_error(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    create(&app, &api.token, json!({ "title": "one", "views": 7 })).await;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "two", "views": 7 } } }))
        .await
        .assert_status(409)
        .assert_json(json!({ "errors": [{ "status": "409", "code": "conflict" }] }));

    Ok(())
}

#[laravel::test]
async fn permission_checks_fill_and_guard_written_values(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, ALL)]).await?;

    api.role
        .give_permission_to(
            &api.resource,
            Action::Create,
            crate::support::names(ALL),
            None,
            Some(json!([
                { "field": "published", "operator": "eq", "value": false },
                { "field": "title", "operator": "in", "values": ["draft", "live"] },
            ])),
            None,
        )
        .await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "draft" } } }))
        .await
        .assert_created()
        .assert_json(json!({ "data": { "attributes": { "published": false } } }));

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "live", "published": true } } }))
        .await
        .assert_created()
        .assert_json(json!({ "data": { "attributes": { "published": false } } }));

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "other" } } }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn anonymous_callers_use_the_public_role_on_open_resources(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;
    create(&app, &api.token, json!({ "title": "hello" })).await;

    app.get("/v1/posts").await.assert_unauthorized();

    let public = app::models::Role::factory()
        .state(|role, _| role.name(app::support::registry::PUBLIC_ROLE))
        .create()
        .await?;
    public
        .give_permission_to(&api.resource, Action::Read, vec!["title".to_string()], None, None, None)
        .await?;

    let mut resource = api.resource.clone();
    laravel::model::update!(resource {
        allow_anonymous_access: true
    })
    .await?;
    app::support::registry::invalidate().await?;

    app.get("/v1/posts")
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_missing_path("data.0.attributes.body");

    app.post("/v1/posts")
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x" } } }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_same_body_is_validated_against_the_callers_own_permission(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, ALL), (Action::Create, &["title", "body"])]).await?;

    let limited = app::models::Role::factory()
        .state(|role, _| role.name("drafter"))
        .create()
        .await?;
    limited
        .give_permission_to(
            &api.resource,
            Action::Create,
            vec!["body".to_string()],
            None,
            None,
            None,
        )
        .await?;
    limited
        .give_permission_to(
            &api.resource,
            Action::Read,
            crate::support::names(ALL),
            None,
            None,
            None,
        )
        .await?;

    let other = app::models::User::factory().create().await?;
    other.assign_role(&limited).await?;
    let other_token = app::support::tokens::issue(&other, "drafter", 3600).await?.token;

    let body = json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "body": "text" } } });

    app.post("/v1/posts")
        .token(&api.token)
        .json(body.clone())
        .await
        .assert_created();

    // `title` is required but this role cannot write it, so it can neither send it nor omit it
    app.post("/v1/posts")
        .token(&other_token)
        .json(body)
        .await
        .assert_forbidden();
    app.post("/v1/posts")
        .token(&other_token)
        .json(json!({ "data": { "type": "posts", "attributes": { "body": "text" } } }))
        .await
        .assert_unprocessable()
        .assert_json(json!({ "errors": [{ "code": "required", "source": { "pointer": "/data/attributes/title" } }] }));

    Ok(())
}

#[laravel::test]
async fn granting_a_permission_takes_effect_even_after_a_refusal_was_cached(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[]).await?;

    app.get("/v1/posts").token(&api.token).await.assert_forbidden();

    api.role
        .give_permission_to(&api.resource, Action::Read, vec!["title".to_string()], None, None, None)
        .await?;

    app.get("/v1/posts").token(&api.token).await.assert_ok();

    Ok(())
}
