use app::actions::fields::{self, Binding, FieldInput};
use app::models::Role;
use app::support::authz::Action;
use laravel::http::Method;
use laravel::testing::prelude::*;

use crate::support::{ALL, names, posts};

const JSON_API: &str = "application/vnd.api+json";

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
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "attributes": { "title": "Hello", "views": 4 } } }));

    app.put(format!("/v1/posts/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Replaced" } } }))
        .header("content-type", JSON_API)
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
        .assert_header("www-authenticate", "Bearer")
        .assert_json(json!({ "errors": [{ "status": "401", "code": "unauthenticated" }] }));

    app.get("/v1/posts").token("garbage").await.assert_unauthorized();

    let issued = app::support::tokens::issue(&api.user, "gone", Some(3600)).await?;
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
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
        .await
        .assert_forbidden();

    // the response of a write never exposes fields the role cannot read
    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "x", "body": "secret" } } }))
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
        .await
        .assert_unprocessable()
        .assert_json(
            json!({ "errors": [{ "code": "unknown_field", "source": { "pointer": "/data/attributes/nope" } }] }),
        );

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "views": "many" } } }))
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
        .await
        .assert_status(409)
        .assert_json(json!({ "errors": [{
            "status": "409",
            "code": "conflict",
            "detail": "a posts record already holds that value for unique field(s) `views`",
        }] }));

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
        .header("content-type", JSON_API)
        .await
        .assert_created()
        .assert_json(json!({ "data": { "attributes": { "published": false } } }));

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "live", "published": true } } }))
        .header("content-type", JSON_API)
        .await
        .assert_created()
        .assert_json(json!({ "data": { "attributes": { "published": false } } }));

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "other" } } }))
        .header("content-type", JSON_API)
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
        .header("content-type", JSON_API)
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
    let other_token = app::support::tokens::issue(&other, "drafter", Some(3600)).await?.token;

    let body = json!({ "data": { "type": "posts", "attributes": { "title": "Hello", "body": "text" } } });

    app.post("/v1/posts")
        .token(&api.token)
        .json(body.clone())
        .header("content-type", JSON_API)
        .await
        .assert_created();

    // `title` is required but this role cannot write it, so it can neither send it nor omit it
    app.post("/v1/posts")
        .token(&other_token)
        .json(body)
        .header("content-type", JSON_API)
        .await
        .assert_forbidden();
    app.post("/v1/posts")
        .token(&other_token)
        .json(json!({ "data": { "type": "posts", "attributes": { "body": "text" } } }))
        .header("content-type", JSON_API)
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

/// `PATCH` and `PUT` must not touch a value the caller had no way to see.
#[laravel::test]
async fn updates_keep_omitted_fields_the_caller_cannot_read(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Create, ALL)]).await?;
    for (name, required, default_value) in [("priority", false, Some(json!("normal"))), ("reference", true, None)] {
        let field = fields::create(FieldInput {
            name: name.to_string(),
            content_type: Some(String::from("string")),
            ..FieldInput::default()
        })
        .await?;
        let binding = Binding {
            required,
            default_value,
            ..Binding::default()
        };
        fields::attach(&field, &api.resource, binding).await?;
    }
    let everything = [ALL, &["priority", "reference"]].concat();
    let author = Role::factory().state(|role, _| role.name("author")).create().await?;
    author
        .give_permission_to(&api.resource, Action::Create, names(&everything), None, None, None)
        .await?;
    author
        .give_permission_to(&api.resource, Action::Update, names(&everything), None, None, None)
        .await?;
    author
        .give_permission_to(
            &api.resource,
            Action::Read,
            names(&["title", "views"]),
            None,
            None,
            None,
        )
        .await?;
    api.user.assign_role(&author).await?;
    let hidden = json!({ "body": "Secret", "published": true, "priority": "high", "reference": "R-1" });
    let mut attributes = hidden.clone();
    attributes["title"] = json!("Hello");
    attributes["views"] = json!(3);
    let id = create(&app, &api.token, attributes).await;
    let path = format!("/v1/posts/{id}");
    let title = |title: &str| json!({ "data": { "type": "posts", "id": id, "attributes": { "title": title } } });

    app.patch(&path)
        .token(&api.token)
        .json(title("Patched"))
        .header("content-type", JSON_API)
        .await
        .assert_ok();
    app.put(&path)
        .token(&api.token)
        .json(title("Replaced"))
        .header("content-type", JSON_API)
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "attributes": { "title": "Replaced", "views": null } } }));

    // A value the caller does send still replaces the hidden one...
    app.put(&path)
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Replaced", "body": null } } }))
        .header("content-type", JSON_API)
        .await
        .assert_ok();

    let reader = Role::factory().state(|role, _| role.name("reader")).create().await?;
    reader
        .give_permission_to(&api.resource, Action::Read, names(&everything), None, None, None)
        .await?;
    api.user.assign_role(&reader).await?;
    let mut kept = hidden;
    kept["body"] = json!(null);
    app.get(&path)
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json(json!({ "data": { "attributes": kept } }));

    Ok(())
}

#[laravel::test]
async fn writes_without_the_jsonapi_content_type_are_unsupported(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;
    let body = json!({ "data": { "type": "posts", "attributes": { "title": "Hello" } } }).to_string();
    let unsupported = json!({ "errors": [{
        "status": "415",
        "code": "unsupported_media_type",
        "title": "Unsupported Media Type",
        "detail": "writes require Content-Type: application/vnd.api+json",
    }] });

    app.post("/v1/posts")
        .token(&api.token)
        .body(body.clone())
        .await
        .assert_status(415)
        .assert_header("content-type", JSON_API)
        .assert_json(unsupported.clone());

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "Hello" } } }))
        .await
        .assert_status(415)
        .assert_header("content-type", JSON_API)
        .assert_json(unsupported.clone());

    app.post("/v1/posts")
        .token(&api.token)
        .header("content-type", "text/plain")
        .body(body)
        .await
        .assert_status(415)
        .assert_header("content-type", JSON_API)
        .assert_json(unsupported);

    let id = create(&app, &api.token, json!({ "title": "Hello" })).await;
    let path = format!("/v1/posts/{id}");

    app.patch(&path)
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Patched" } } }))
        .await
        .assert_status(415);

    app.put(&path)
        .token(&api.token)
        .header("content-type", "text/plain")
        .body(json!({ "data": { "type": "posts", "id": id, "attributes": { "title": "Replaced" } } }).to_string())
        .await
        .assert_status(415);

    app.post("/v1/posts")
        .token(&api.token)
        .header("content-type", "application/vnd.api+json; charset=utf-8")
        .body(json!({ "data": { "type": "posts", "attributes": { "title": "Charset" } } }).to_string())
        .await
        .assert_created();

    Ok(())
}

#[laravel::test]
async fn unauthenticated_get_v1_is_a_jsonapi_unauthorized(app: Application) -> laravel::Result<()> {
    posts(&app, &everything()).await?;

    app.get("/v1")
        .await
        .assert_unauthorized()
        .assert_header("content-type", JSON_API)
        .assert_json(json!({ "errors": [{
            "status": "401",
            "code": "unauthenticated",
            "detail": "send a credential as `Authorization: Bearer <token>`",
        }] }));

    Ok(())
}

#[laravel::test]
async fn get_v1_lists_enabled_resources_the_caller_can_read(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;

    app.get("/v1")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_header("content-type", JSON_API)
        .assert_json(json!({
            "data": [{
                "type": "resources",
                "id": "posts",
                "attributes": { "name": "posts" },
                "links": { "related": "/v1/posts" },
            }],
            "links": { "self": "/v1" },
        }));

    Ok(())
}

#[laravel::test]
async fn update_and_delete_hide_rows_the_read_grant_hides(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;
    let hidden = create(&app, &api.token, json!({ "title": "Hidden", "published": true })).await;
    let visible = create(&app, &api.token, json!({ "title": "Visible", "published": false })).await;

    api.role.revoke_permission_to(api.resource.id, Action::Read).await?;
    api.role
        .give_permission_to(
            &api.resource,
            Action::Read,
            names(ALL),
            Some(json!([{ "field": "published", "operator": "eq", "value": false }])),
            None,
            None,
        )
        .await?;
    app::support::registry::invalidate().await?;

    app.get(format!("/v1/posts/{hidden}"))
        .token(&api.token)
        .await
        .assert_not_found();
    app.patch(format!("/v1/posts/{hidden}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": hidden, "attributes": { "views": 9 } } }))
        .header("content-type", JSON_API)
        .await
        .assert_not_found();
    app.delete(format!("/v1/posts/{hidden}"))
        .token(&api.token)
        .await
        .assert_not_found();
    app.get(format!("/v1/posts/{visible}"))
        .token(&api.token)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn relation_writes_reject_ids_that_are_not_live(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;
    let author = fields::create(FieldInput {
        name: String::from("author_id"),
        content_type: Some(String::from("relation")),
        relations: Some(json!({
            "resource": "auth_users",
            "type": "many-to-one",
            "name": "author",
        })),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&author, &api.resource, Binding::default()).await?;
    for action in [Action::Read, Action::Create] {
        api.role.revoke_permission_to(api.resource.id, action).await?;
        api.role
            .give_permission_to(&api.resource, action, names(&["title", "author_id"]), None, None, None)
            .await?;
    }
    app::support::registry::invalidate().await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({
            "data": {
                "type": "posts",
                "attributes": {
                    "title": "Dangling",
                    "author_id": "00000000-0000-4000-8000-000000000000",
                },
            },
        }))
        .header("content-type", JSON_API)
        .await
        .assert_unprocessable();

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({
            "data": {
                "type": "posts",
                "attributes": {
                    "title": "Linked",
                    "author_id": api.user.id.to_string(),
                },
            },
        }))
        .header("content-type", JSON_API)
        .await
        .assert_created();

    Ok(())
}

#[laravel::test]
async fn options_on_a_read_only_resource_lists_read_methods(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &everything()).await?;
    let mut resource = api.resource.clone();
    laravel::model::update!(resource { read_only: true }).await?;
    app::support::registry::invalidate().await?;

    app.request(Method::OPTIONS, "/v1/posts")
        .await
        .assert_ok()
        .assert_header("allow", "GET, HEAD");
    app.request(Method::OPTIONS, "/v1/posts/00000000-0000-4000-8000-000000000000")
        .await
        .assert_ok()
        .assert_header("allow", "GET, HEAD");

    Ok(())
}
