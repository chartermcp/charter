//! Who can reach `/v1/metadata`.
//!
//! It takes an ordinary Charter credential — session cookie or API key — whose
//! user has `admin_since` set. The free-text `role` column has nothing to do
//! with it, which is what
//! [`step_a_user_whose_role_column_says_admin_is_still_refused`] pins.
//!
//! Every rejection is `401`, never `403`, so nobody can probe which addresses
//! are operators.
//!
//! Chained onto one `TestApp::spawn()` so a single Postgres testcontainer
//! covers every gate behavior; each step uses its own unique address so steps
//! stay independent.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, step, unique_email};
use serde_json::{Value, json};
use uuid::Uuid;

const RESOURCES_PATH: &str = "/v1/metadata/resources";

async fn signup_user(app: &TestApp, client: &reqwest::Client) -> Uuid {
    app.signup(
        client,
        "Md Tester",
        &unique_email("md"),
        "correct-horse-battery-staple",
    )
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

async fn get_resources_with_key(app: &TestApp, key: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(key)
        .send()
        .await
        .expect("request completes")
}

async fn assert_unauthorized(response: reqwest::Response) {
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

async fn step_metadata_rejects_anonymous_with_401(app: &TestApp) {
    step("metadata_rejects_anonymous_with_401");
    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

async fn step_metadata_rejects_anonymous_post_with_401(app: &TestApp) {
    step("metadata_rejects_anonymous_post_with_401");
    let response = reqwest::Client::new()
        .post(app.url(RESOURCES_PATH))
        .json(&json!({ "name": "should_not_create" }))
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

/// **The regression test this restructure exists for.**
///
/// `metadata_users.role == "admin"` was once the entire wall between an API
/// consumer and `delete_resource`. Only `admin_since` counts now, so setting
/// that column must be inert.
async fn step_a_user_whose_role_column_says_admin_is_still_refused(app: &TestApp) {
    step("a_user_whose_role_column_says_admin_is_still_refused");
    let client = TestApp::cookie_client();
    let user_id = signup_user(app, &client).await;
    app.set_role(user_id, "admin").await;

    // Their session cookie.
    let via_cookie = client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(via_cookie).await;

    // And their API key, which inherits the same role.
    let key = mint_api_key(app, &client).await;
    assert_unauthorized(get_resources_with_key(app, &key).await).await;
}

async fn step_metadata_rejects_a_plain_user_cookie(app: &TestApp) {
    step("metadata_rejects_a_plain_user_cookie");
    let client = TestApp::cookie_client();
    let _ = signup_user(app, &client).await;

    let response = client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

async fn step_metadata_rejects_a_garbage_bearer_token(app: &TestApp) {
    step("metadata_rejects_a_garbage_bearer_token");
    for token in ["sna_not_a_real_key", "not-a-jwt", "a.b.c"] {
        let response = get_resources_with_key(app, token).await;
        assert_eq!(response.status(), 401, "{token} should be refused");
    }
}

async fn step_rejects_a_non_admin_users_api_key(app: &TestApp) {
    step("rejects_a_non_admin_users_api_key");
    let client = TestApp::cookie_client();
    let _ = signup_user(app, &client).await;
    let key = mint_api_key(app, &client).await;

    assert_unauthorized(get_resources_with_key(app, &key).await).await;
}

/// A machine identity is just a user with no credential row, so it is refused
/// for the same reason a person without `admin_since` is.
async fn step_rejects_a_service_account_key_from_a_non_admin(app: &TestApp) {
    step("rejects_a_service_account_key_from_a_non_admin");
    let id = app
        .create_service_account("Robot", &unique_email("robot"), "agent")
        .await;
    let key = app.service_account_key(id).await;

    assert_unauthorized(get_resources_with_key(app, &key).await).await;
}

async fn step_an_admin_session_cookie_can_list_resources(app: &TestApp) {
    step("an_admin_session_cookie_can_list_resources");
    let client = TestApp::cookie_client();
    let user_id = signup_user(app, &client).await;
    app.set_admin(user_id, true).await;

    let response = client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

async fn step_an_admin_api_key_can_create_a_resource(app: &TestApp) {
    step("an_admin_api_key_can_create_a_resource");
    let key = app.admin_token(&unique_email("ops-create")).await;

    let response = reqwest::Client::new()
        .post(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .json(&json!({ "name": "widgets" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("resources"));
    assert_eq!(body["data"]["attributes"]["name"], json!("widgets"));
}

/// A ban stops an operator the same way it stops any other user.
async fn step_rejects_a_banned_admin(app: &TestApp) {
    step("rejects_a_banned_admin");
    let email = unique_email("ops-banned");
    let key = app.admin_token(&email).await;
    assert_eq!(
        get_resources_with_key(app, &key).await.status(),
        200,
        "precondition: the key works"
    );

    let user_id = app.user_id_by_email(&email).await;
    app.set_user_banned(user_id, true).await;

    assert_unauthorized(get_resources_with_key(app, &key).await).await;
}

/// The guard on the 60s auth cache: a key that just authenticated must stop
/// working the moment `admin_since` is cleared, without waiting for the entry
/// to age out.
async fn step_revoking_admin_since_takes_effect_without_waiting_for_the_cache(app: &TestApp) {
    step("revoking_admin_since_takes_effect_without_waiting_for_the_cache");
    let email = unique_email("ops-revoked");
    let key = app.admin_token(&email).await;
    assert_eq!(
        get_resources_with_key(app, &key).await.status(),
        200,
        "precondition: the key works"
    );

    let user_id = app.user_id_by_email(&email).await;
    app.set_admin(user_id, false).await;

    assert_unauthorized(get_resources_with_key(app, &key).await).await;
}

/// Granting operator access changes nothing about which rows the data plane
/// lets them touch: `role` is untouched, so permissions resolve as before.
async fn step_granting_admin_does_not_change_the_data_plane_role(app: &TestApp) {
    step("granting_admin_does_not_change_the_data_plane_role");
    let client = TestApp::cookie_client();
    let user_id = signup_user(app, &client).await;
    app.set_admin(user_id, true).await;

    let response = client
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["data"]["attributes"]["role"],
        json!("user"),
        "admin_since must not touch the data-plane role"
    );
}

/// Addresses are matched case-insensitively, so an operator seeded in mixed
/// case still resolves.
async fn step_an_admin_is_found_case_insensitively_by_email(app: &TestApp) {
    step("an_admin_is_found_case_insensitively_by_email");
    let email = unique_email("Ops-Mixed-Case");
    let user_id = app.seed_admin(&email, "Ops").await;

    assert_eq!(
        app.user_id_by_email(&email.to_lowercase()).await,
        user_id,
        "lower-casing the address finds the same operator"
    );

    let key = app.service_account_key(user_id).await;
    assert_eq!(get_resources_with_key(app, &key).await.status(), 200);
}

#[tokio::test]
async fn control_plane_gate_behaviors() {
    let app = TestApp::spawn().await;

    step_metadata_rejects_anonymous_with_401(&app).await;
    step_metadata_rejects_anonymous_post_with_401(&app).await;
    step_a_user_whose_role_column_says_admin_is_still_refused(&app).await;
    step_metadata_rejects_a_plain_user_cookie(&app).await;
    step_metadata_rejects_a_garbage_bearer_token(&app).await;
    step_rejects_a_non_admin_users_api_key(&app).await;
    step_rejects_a_service_account_key_from_a_non_admin(&app).await;
    step_an_admin_session_cookie_can_list_resources(&app).await;
    step_an_admin_api_key_can_create_a_resource(&app).await;
    step_rejects_a_banned_admin(&app).await;
    step_revoking_admin_since_takes_effect_without_waiting_for_the_cache(&app).await;
    step_granting_admin_does_not_change_the_data_plane_role(&app).await;
    step_an_admin_is_found_case_insensitively_by_email(&app).await;
}
