//! End-to-end coverage for the reusable-field split over HTTP: a field
//! `definition` (`/registry/fields`) is resource-agnostic, and per-resource
//! rules (`required`, `validations`, `generated_from`, …) live on the
//! `resource↔field` binding (`/registry/resources/{resource}/fields`).
//!
//! Every step shares one `TestApp`/Postgres container and one admin identity,
//! chained in the order the plan lays out: rules-are-per-binding, then the
//! JSON:API shapes, then the `bound` guard on a definition mutation/delete,
//! then `generated_from` cross-checks, then index provisioning on attach.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, attach_field, create_field, step, unique_email};
use kernel::db::Manager;
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// Create a resource through the admin API, then provision its physical data
/// table + GIN index directly — `POST /registry/resources` only writes
/// registry metadata, mirroring what `metadata_cache.rs` already relies on.
async fn create_resource_with_table(app: &TestApp, admin_token: &str, name: &str) -> Uuid {
    let response = reqwest::Client::new()
        .post(app.url("/registry/resources"))
        .bearer_auth(admin_token)
        .json(&json!({ "name": name, "enabled": true, "allow_anonymous_access": false }))
        .send()
        .await
        .expect("create resource");
    assert_eq!(
        response.status(),
        201,
        "resource create should be 201: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("resource json");
    let id = body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("resource id in response");

    let manager = kernel::db::schema_manager(&app.pool);
    manager
        .ensure_table(name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(name)
        .await
        .expect("ensure_data_gin_index");
    id
}

/// Grant `role` create+read permissions scoped to `fields` on `resource_id`,
/// through the admin API.
async fn grant_create_and_read(app: &TestApp, admin_token: &str, resource_id: Uuid, role: &str) {
    for action in ["create", "read"] {
        let response = reqwest::Client::new()
            .post(app.url("/registry/permissions"))
            .bearer_auth(admin_token)
            .json(&json!({
                "resource_id": resource_id,
                "role": role,
                "action": action,
                "fields": ["title"],
            }))
            .send()
            .await
            .expect("grant permission");
        assert_eq!(
            response.status(),
            201,
            "permission grant should be 201: {:?}",
            response.text().await.ok()
        );
    }
}

async fn status_and_body(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

#[tokio::test]
async fn resource_field_binding_lifecycle() {
    let app = TestApp::spawn().await;
    let admin_token = app.admin_token(&unique_email("admin")).await;

    let articles_id = create_resource_with_table(&app, &admin_token, "articles").await;
    let notes_id = create_resource_with_table(&app, &admin_token, "notes").await;

    let title_id = step_rules_are_per_binding(&app, &admin_token, articles_id, notes_id).await;
    step_definition_vs_binding_shapes(&app, &admin_token, articles_id, title_id).await;
    step_type_change_on_bound_definition_is_422_bound(&app, &admin_token, title_id).await;
    step_delete_bound_definition_is_409_then_204_once_detached(&app, &admin_token, title_id).await;
    step_generated_from_must_name_a_sibling(&app, &admin_token).await;
    step_attach_provisions_and_detach_drops_the_index(&app, &admin_token).await;
}

/// Attach the same `title` definition to two resources with different rules
/// and prove a request against one resource doesn't see the other's rules.
async fn step_rules_are_per_binding(
    app: &TestApp,
    admin_token: &str,
    articles_id: Uuid,
    notes_id: Uuid,
) -> Uuid {
    step("rules_are_per_binding");

    let title_id = create_field(
        app,
        admin_token,
        json!({ "name": "title", "type": "string" }),
    )
    .await;

    attach_field(
        app,
        admin_token,
        "articles",
        json!({
            "field": title_id,
            "required": true,
            "validations": [{ "rule": "minLength", "value": 3 }],
        }),
    )
    .await;
    attach_field(app, admin_token, "notes", json!({ "field": title_id })).await;

    let (user, _user_id) = app
        .signup_with_role("Writer", &unique_email("writer"), PASSWORD, None)
        .await;
    grant_create_and_read(app, admin_token, articles_id, "user").await;
    grant_create_and_read(app, admin_token, notes_id, "user").await;

    let short_title_articles = user
        .post(app.url("/v1/articles"))
        .json(&json!({ "data": { "type": "articles", "attributes": { "title": "ab" } } }))
        .send()
        .await
        .expect("post short title to articles");
    let (status, body) = status_and_body(short_title_articles).await;
    assert_eq!(status, 422, "articles enforces minLength: {body}");
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/title")
    );

    let short_title_notes = user
        .post(app.url("/v1/notes"))
        .json(&json!({ "data": { "type": "notes", "attributes": { "title": "ab" } } }))
        .send()
        .await
        .expect("post short title to notes");
    assert_eq!(
        short_title_notes.status(),
        201,
        "notes has no minLength rule on this binding: {:?}",
        short_title_notes.text().await.ok()
    );

    let missing_title_articles = user
        .post(app.url("/v1/articles"))
        .json(&json!({ "data": { "type": "articles", "attributes": {} } }))
        .send()
        .await
        .expect("post missing title to articles");
    let (status, body) = status_and_body(missing_title_articles).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("required"));

    let missing_title_notes = user
        .post(app.url("/v1/notes"))
        .json(&json!({ "data": { "type": "notes", "attributes": {} } }))
        .send()
        .await
        .expect("post missing title to notes");
    assert_eq!(
        missing_title_notes.status(),
        201,
        "notes' binding doesn't require title: {:?}",
        missing_title_notes.text().await.ok()
    );

    title_id
}

/// A binding carries the full effective shape plus both relationships; a
/// bare definition carries neither the per-resource rules nor any
/// relationship.
async fn step_definition_vs_binding_shapes(
    app: &TestApp,
    admin_token: &str,
    articles_id: Uuid,
    title_id: Uuid,
) {
    step("definition_vs_binding_shapes");

    let list = reqwest::Client::new()
        .get(app.url("/registry/resources/articles/fields"))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("list bindings");
    assert_eq!(list.status(), 200);
    let listed: Value = list.json().await.expect("list json");
    let items = listed["data"].as_array().expect("data array");
    assert_eq!(items.len(), 1, "articles has exactly one binding: {listed}");
    let binding = &items[0];
    assert_eq!(binding["type"], json!("resource-fields"));
    assert_eq!(
        binding["relationships"]["resource"]["data"]["id"].as_str(),
        Some(articles_id.to_string().as_str())
    );
    assert_eq!(
        binding["relationships"]["field"]["data"]["id"].as_str(),
        Some(title_id.to_string().as_str())
    );
    assert_eq!(binding["attributes"]["required"], json!(true));

    let show = reqwest::Client::new()
        .get(app.url(&format!("/registry/fields/{title_id}")))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("get definition");
    assert_eq!(show.status(), 200);
    let shown: Value = show.json().await.expect("show json");
    assert!(
        shown["data"]["attributes"].get("required").is_none(),
        "a definition carries no binding attributes: {shown}"
    );
    assert!(
        shown["data"]["attributes"].get("validations").is_none(),
        "a definition carries no binding attributes: {shown}"
    );
    assert!(
        shown["data"]["relationships"].is_null(),
        "a definition carries no relationships: {shown}"
    );
}

/// A `type` change is rejected with `422 bound` while the definition still
/// has bindings; any other attribute patches through normally.
async fn step_type_change_on_bound_definition_is_422_bound(
    app: &TestApp,
    admin_token: &str,
    title_id: Uuid,
) {
    step("type_change_on_bound_definition_is_422_bound");

    let response = reqwest::Client::new()
        .patch(app.url(&format!("/registry/fields/{title_id}")))
        .bearer_auth(admin_token)
        .json(&json!({ "type": "text" }))
        .send()
        .await
        .expect("patch type");
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert!(
        body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["code"] == json!("bound")),
        "expected a `bound` error: {body}"
    );

    let response = reqwest::Client::new()
        .patch(app.url(&format!("/registry/fields/{title_id}")))
        .bearer_auth(admin_token)
        .json(&json!({ "display_name": "Title" }))
        .send()
        .await
        .expect("patch display_name");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("patch json");
    assert_eq!(body["data"]["attributes"]["display_name"], json!("Title"));
}

/// Deleting a still-bound definition is refused (`409 bound`); once both
/// bindings are detached, both the detaches and the definition delete
/// succeed.
async fn step_delete_bound_definition_is_409_then_204_once_detached(
    app: &TestApp,
    admin_token: &str,
    title_id: Uuid,
) {
    step("delete_bound_definition_is_409_then_204_once_detached");

    let response = reqwest::Client::new()
        .delete(app.url(&format!("/registry/fields/{title_id}")))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("delete bound field");
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 409);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("bound"));

    let detach_articles = reqwest::Client::new()
        .delete(app.url("/registry/resources/articles/fields/title"))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("detach from articles");
    assert_eq!(detach_articles.status(), 204);

    let detach_notes = reqwest::Client::new()
        .delete(app.url("/registry/resources/notes/fields/title"))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("detach from notes");
    assert_eq!(detach_notes.status(), 204);

    let delete = reqwest::Client::new()
        .delete(app.url(&format!("/registry/fields/{title_id}")))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("delete field");
    assert_eq!(delete.status(), 204, "detached definition deletes cleanly");
}

/// `generated_from.source_field` must name a field already bound to the same
/// resource — attaching before that sibling exists is rejected, attaching
/// after it exists succeeds.
async fn step_generated_from_must_name_a_sibling(app: &TestApp, admin_token: &str) {
    step("generated_from_must_name_a_sibling");

    let slug_id = create_field(
        app,
        admin_token,
        json!({ "name": "slug", "type": "string" }),
    )
    .await;

    let response = reqwest::Client::new()
        .post(app.url("/registry/resources/articles/fields"))
        .bearer_auth(admin_token)
        .json(&json!({
            "field": slug_id,
            "generated_from": { "source_field": "nope", "transform": "slug" },
        }))
        .send()
        .await
        .expect("attach with unknown source_field");
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert!(
        body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["code"] == json!("unknown_source_field")),
        "expected `unknown_source_field`: {body}"
    );

    // `title` was deleted in the previous step, so re-create it fresh and
    // attach it back to `articles` before `slug` can reference it.
    let title_id = create_field(
        app,
        admin_token,
        json!({ "name": "title", "type": "string" }),
    )
    .await;
    attach_field(app, admin_token, "articles", json!({ "field": title_id })).await;

    let attached_slug = attach_field(
        app,
        admin_token,
        "articles",
        json!({
            "field": slug_id,
            "generated_from": { "source_field": "title", "transform": "slug" },
        }),
    )
    .await;
    assert_eq!(
        attached_slug["data"]["attributes"]["generated_from"]["source_field"],
        json!("title")
    );
}

/// Attaching a `sortable: true` binding provisions the jsonb btree index on
/// the resource's real table; detaching drops it.
async fn step_attach_provisions_and_detach_drops_the_index(app: &TestApp, admin_token: &str) {
    step("attach_provisions_and_detach_drops_the_index");

    let views_id = create_field(
        app,
        admin_token,
        json!({ "name": "views", "type": "number" }),
    )
    .await;
    attach_field(
        app,
        admin_token,
        "articles",
        json!({ "field": views_id, "sortable": true }),
    )
    .await;

    let index_name = Manager::data_key_index_name("articles", "views");
    let tablenames: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT tablename FROM pg_indexes WHERE indexname = '{index_name}'"
    )))
    .fetch_all(app.pg())
    .await
    .expect("pg_indexes query succeeds");
    assert_eq!(
        tablenames,
        vec!["articles".to_owned()],
        "sortable: true must provision the btree index on attach"
    );

    let detach = reqwest::Client::new()
        .delete(app.url("/registry/resources/articles/fields/views"))
        .bearer_auth(admin_token)
        .send()
        .await
        .expect("detach views");
    assert_eq!(detach.status(), 204);

    let tablenames: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT tablename FROM pg_indexes WHERE indexname = '{index_name}'"
    )))
    .fetch_all(app.pg())
    .await
    .expect("pg_indexes query succeeds");
    assert!(tablenames.is_empty(), "detach must drop the physical index");
}
