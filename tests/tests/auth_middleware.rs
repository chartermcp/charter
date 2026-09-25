//! Coverage for auth middleware credential paths the public sign-in API can't
//! exercise directly: a signed cookie for a token with no session row, a
//! cookie with a bad signature, and the historical hardcoded stub bearer token.
//!
//! Also covers the resource-plane contract in `resource_context`: missing
//! credentials may become anonymous, but a present-but-invalid bearer or
//! cookie must 401 even when the resource allows anonymous access.
//!
//! Scenarios chain `step_*` calls against one shared `TestApp`; none of the
//! steps depends on state left by another, so the order is arbitrary.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::Arc;

use integration_tests::{TestApp, assert_json_api_error, ensure_field, step};
use kernel::db::{
    AttachField, CreateField, CreatePermission, CreateResource, Permissions, ResourceFields,
    Resources,
};
use serde_json::{Value, json};
use uuid::Uuid;

async fn step_rejects_a_correctly_signed_cookie_for_a_token_with_no_session_row(app: &TestApp) {
    step("rejects_a_correctly_signed_cookie_for_a_token_with_no_session_row");
    // Signs a token with the middleware's key but skips creating a matching
    // `sessions` row — something a real sign-in can't produce.
    let phantom_token = Uuid::new_v4().simple().to_string();

    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .header("Cookie", app.signed_session_cookie(&phantom_token))
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        401,
        "a correctly signed cookie for a non-existent session must be rejected"
    );
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("session_expired"),
        "a signature that verifies but has no backing row reads as an absent/expired session"
    );
}

async fn step_rejects_a_cookie_with_an_invalid_signature(app: &TestApp) {
    step("rejects_a_cookie_with_an_invalid_signature");
    // A present session cookie whose HMAC fails is a credential the caller
    // meant to use, not "no cookie" — otherwise a tampered cookie would fall
    // open to anonymous on resources that allow it.
    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .header(
            "Cookie",
            format!(
                "{}=tampered-unsigned-value",
                integration_tests::SESSION_COOKIE_NAME
            ),
        )
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        401,
        "an unsigned/tampered session cookie must be rejected"
    );
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials"),
        "a present cookie whose signature fails to verify is invalid credentials, not missing"
    );
}

async fn step_rejects_the_historical_hardcoded_stub_bearer_token(app: &TestApp) {
    step("rejects_the_historical_hardcoded_stub_bearer_token");
    // Regression guard: the middleware once accepted a literal "123456" stub
    // bearer token during early development.
    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .header("Authorization", "Bearer 123456")
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        401,
        "the hardcoded stub token must be rejected"
    );
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials")
    );
}

/// Register a resource with a provisioned data table and a `title` field.
/// When `allow_anonymous` is set, also seeds an `anonymous` read permission
/// so a missing-credential request can actually succeed as anonymous.
async fn seed_resource(app: &TestApp, name: &str, allow_anonymous: bool) {
    let db = app.db();

    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(allow_anonymous),
            ..Default::default()
        })
        .await
        .expect("create resource");

    let manager = kernel::db::schema_manager(&app.pool);
    manager
        .ensure_table(name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(name)
        .await
        .expect("ensure_data_gin_index");

    let title = ensure_field(
        &db,
        CreateField {
            name: "title".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        },
    )
    .await;
    ResourceFields::new(Arc::clone(&db))
        .attach(AttachField {
            resource_id: resource.id,
            field_id: title.id,
            ..Default::default()
        })
        .await
        .expect("attach title field");

    if allow_anonymous {
        Permissions::new(Arc::clone(&db))
            .create(CreatePermission {
                resource_id: resource.id,
                role: "anonymous".to_owned(),
                action: "read".to_owned(),
                fields: json!(["title"]),
                filters: None,
                checks: None,
            })
            .await
            .expect("seed anonymous read permission");
    }

    let table = kernel::db::safe_table_name(name);
    let _row_id: Uuid = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO \"{table}\" (data) VALUES (jsonb_build_object('title', 'Sample')) \
         RETURNING id"
    )))
    .fetch_one(app.pg())
    .await
    .expect("seed row");
}

async fn step_missing_credentials_on_an_anonymous_resource_succeed(app: &TestApp) {
    step("missing_credentials_on_an_anonymous_resource_succeed");
    seed_resource(app, "notices_anon", true).await;

    let response = reqwest::Client::new()
        .get(app.url("/v1/notices_anon"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        200,
        "missing credentials on an allow_anonymous_access resource must still be anonymous"
    );
}

async fn step_garbage_bearer_on_an_anonymous_resource_is_401(app: &TestApp) {
    step("garbage_bearer_on_an_anonymous_resource_is_401");
    // Seeded in the previous step; a garbage bearer must not fall open to
    // the anonymous role that resource grants.
    let response = reqwest::Client::new()
        .get(app.url("/v1/notices_anon"))
        .header("Authorization", "Bearer not-a-real-api-key")
        .send()
        .await
        .expect("request completes");

    let body = assert_json_api_error(response, 401).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials"),
        "a present-but-invalid bearer must 401, not continue as anonymous"
    );
}

async fn step_invalid_cookie_on_an_anonymous_resource_is_401(app: &TestApp) {
    step("invalid_cookie_on_an_anonymous_resource_is_401");
    let response = reqwest::Client::new()
        .get(app.url("/v1/notices_anon"))
        .header(
            "Cookie",
            format!(
                "{}=tampered-unsigned-value",
                integration_tests::SESSION_COOKIE_NAME
            ),
        )
        .send()
        .await
        .expect("request completes");

    let body = assert_json_api_error(response, 401).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials"),
        "a present-but-invalid cookie must 401, not continue as anonymous"
    );
}

async fn step_garbage_bearer_on_a_private_resource_is_still_401(app: &TestApp) {
    step("garbage_bearer_on_a_private_resource_is_still_401");
    seed_resource(app, "secrets_private", false).await;

    let response = reqwest::Client::new()
        .get(app.url("/v1/secrets_private"))
        .header("Authorization", "Bearer not-a-real-api-key")
        .send()
        .await
        .expect("request completes");

    let body = assert_json_api_error(response, 401).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials"),
        "an invalid token on a private resource must still 401"
    );
}

#[tokio::test]
async fn auth_middleware_rejection_paths() {
    let app = TestApp::spawn().await;

    step_rejects_a_correctly_signed_cookie_for_a_token_with_no_session_row(&app).await;
    step_rejects_a_cookie_with_an_invalid_signature(&app).await;
    step_rejects_the_historical_hardcoded_stub_bearer_token(&app).await;
}

#[tokio::test]
async fn invalid_credentials_do_not_become_anonymous() {
    let app = TestApp::spawn().await;

    step_missing_credentials_on_an_anonymous_resource_succeed(&app).await;
    step_garbage_bearer_on_an_anonymous_resource_is_401(&app).await;
    step_invalid_cookie_on_an_anonymous_resource_is_401(&app).await;
    step_garbage_bearer_on_a_private_resource_is_still_401(&app).await;
}
