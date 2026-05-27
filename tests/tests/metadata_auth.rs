//! Integration tests for admin-role enforcement on `/v1/metadata`.
//!
//! Contract under test:
//!   - Every metadata route requires authentication (cookie session or
//!     `Authorization: Bearer <api-key>`).
//!   - The authenticated user's `role` must equal `AuthConfig.admin_role`
//!     (default `"admin"`, controllable via `SNAAPI_ADMIN_ROLE`).
//!
//! Error envelopes follow `metadata::ApiError`'s JSON:API convention
//! (lowercase `code`, e.g. `"unauthorized"`, `"forbidden"`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

const RESOURCES_PATH: &str = "/v1/metadata/resources";

async fn signup_user(app: &TestApp, client: &reqwest::Client) -> Uuid {
    let email = format!("md-{}@example.test", Uuid::new_v4());
    app.signup(client, "Md Tester", &email, "correct-horse-battery-staple")
        .await
}

async fn mint_api_key(app: &TestApp, client: &reqwest::Client) -> String {
    let response = client
        .post(app.url("/api/auth/api-key"))
        .json(&json!({ "name": "metadata-test" }))
        .send()
        .await
        .expect("create-key completes");
    assert_eq!(response.status(), 201, "create-key should be 201");
    let body: Value = response.json().await.expect("json body");
    body["meta"]["key"]
        .as_str()
        .expect("plaintext key in meta")
        .to_owned()
}

#[tokio::test]
async fn metadata_rejects_anonymous_with_401() {
    let app = TestApp::spawn().await;

    let anon = reqwest::Client::new();
    let response = anon
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

#[tokio::test]
async fn metadata_rejects_anonymous_post_with_401() {
    let app = TestApp::spawn().await;

    let anon = reqwest::Client::new();
    let response = anon
        .post(app.url(RESOURCES_PATH))
        .json(&json!({ "name": "should_not_create" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

#[tokio::test]
async fn metadata_rejects_non_admin_cookie_with_403() {
    let app = TestApp::spawn().await;

    // Default role is "user" — not admin.
    let _ = signup_user(&app, &app.client).await;

    let response = app
        .client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 403);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

#[tokio::test]
async fn metadata_rejects_non_admin_bearer_with_403() {
    let app = TestApp::spawn().await;

    let _ = signup_user(&app, &app.client).await;
    let key = mint_api_key(&app, &app.client).await;

    let bearer = reqwest::Client::new();
    let response = bearer
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 403);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

#[tokio::test]
async fn metadata_admin_cookie_can_list_resources() {
    let app = TestApp::spawn().await;

    let user_id = signup_user(&app, &app.client).await;
    app.set_role(user_id, "admin").await;

    let response = app
        .client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

#[tokio::test]
async fn metadata_admin_cookie_can_create_resource() {
    let app = TestApp::spawn().await;

    let user_id = signup_user(&app, &app.client).await;
    app.set_role(user_id, "admin").await;

    let response = app
        .client
        .post(app.url(RESOURCES_PATH))
        .json(&json!({ "name": "widgets" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("resources"));
    assert_eq!(body["data"]["attributes"]["name"], json!("widgets"));
}

#[tokio::test]
async fn metadata_admin_bearer_can_list_resources() {
    let app = TestApp::spawn().await;

    let user_id = signup_user(&app, &app.client).await;
    app.set_role(user_id, "admin").await;
    let key = mint_api_key(&app, &app.client).await;

    let bearer = reqwest::Client::new();
    let response = bearer
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

#[tokio::test]
async fn metadata_custom_admin_role_via_config() {
    // SNAAPI_ADMIN_ROLE=ops at the env layer maps to AuthConfig.admin_role
    // at the type layer. spawn_with lets the test pick the value directly.
    let app = TestApp::spawn_with(|cfg| {
        cfg.admin_role = "ops".into();
    })
    .await;

    // "admin"-roled user is NOT admin under this config.
    let admin_client = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("admin client");
    let admin_id = signup_user(&app, &admin_client).await;
    app.set_role(admin_id, "admin").await;

    let denied = admin_client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("denied request");
    assert_eq!(denied.status(), 403, "'admin' role should not match 'ops'");

    // "ops"-roled user IS admin under this config.
    let ops_client = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("ops client");
    let ops_id = signup_user(&app, &ops_client).await;
    app.set_role(ops_id, "ops").await;

    let allowed = ops_client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("allowed request");
    assert_eq!(allowed.status(), 200);
}

#[tokio::test]
async fn metadata_rejects_invalid_bearer_with_401() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth("sna_not_a_real_key")
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}
