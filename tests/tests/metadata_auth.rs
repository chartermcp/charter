//! Who can reach `/v1/metadata`.
//!
//! It takes a bearer JWT matching a row in `admins`. Nothing about a user grants
//! it, which is why `admins` is its own table — see
//! [`a_user_whose_role_column_says_admin_is_still_refused`].
//!
//! Every rejection is `401`, never `403`, so nobody can probe which addresses
//! are operators.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, unique_email};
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

async fn assert_unauthorized(response: reqwest::Response) {
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

#[tokio::test]
async fn metadata_rejects_anonymous_with_401() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

#[tokio::test]
async fn metadata_rejects_anonymous_post_with_401() {
    let app = TestApp::spawn().await;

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
/// Before the split, `users.role == "admin"` was the entire wall between an API
/// consumer and `delete_resource`. Setting that column must now be inert.
#[tokio::test]
async fn a_user_whose_role_column_says_admin_is_still_refused() {
    let app = TestApp::spawn().await;

    let user_id = signup_user(&app, &app.client).await;
    app.set_role(user_id, "admin").await;

    // Their session cookie.
    let via_cookie = app
        .client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(via_cookie).await;

    // And their API key, which inherits the same role.
    let key = mint_api_key(&app, &app.client).await;
    let via_key = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(via_key).await;
}

#[tokio::test]
async fn metadata_rejects_a_plain_user_cookie() {
    let app = TestApp::spawn().await;
    let _ = signup_user(&app, &app.client).await;

    let response = app
        .client
        .get(app.url(RESOURCES_PATH))
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

#[tokio::test]
async fn metadata_rejects_a_data_plane_api_key() {
    let app = TestApp::spawn().await;
    let _ = signup_user(&app, &app.client).await;
    let key = mint_api_key(&app, &app.client).await;

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

#[tokio::test]
async fn metadata_rejects_a_service_account_key() {
    let app = TestApp::spawn().await;
    let account_id = app.create_service_account("ci", "admin").await;
    let key = app.service_account_key(account_id).await;

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    // Even with the literal role `admin`: a service account is a data-plane
    // identity, and the control plane doesn't consult roles at all.
    assert_unauthorized(response).await;
}

#[tokio::test]
async fn an_admin_token_can_list_resources() {
    let app = TestApp::spawn().await;
    let token = app.admin_token("ops@example.test").await;

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

#[tokio::test]
async fn an_admin_token_can_create_a_resource() {
    let app = TestApp::spawn().await;
    let token = app.admin_token("ops@example.test").await;

    let response = reqwest::Client::new()
        .post(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .json(&json!({ "name": "widgets" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("resources"));
    assert_eq!(body["data"]["attributes"]["name"], json!("widgets"));
}

/// A token that is correctly formed and correctly signed — just not by a key
/// this deployment trusts. This is the forged-token case.
#[tokio::test]
async fn a_token_from_another_issuer_is_refused() {
    let app = TestApp::spawn().await;
    app.seed_admin("ops@example.test", "Ops").await;
    let forged = TestApp::foreign_admin_jwt("ops@example.test");

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&forged)
        .send()
        .await
        .expect("request completes");

    assert_unauthorized(response).await;
}

/// No just-in-time provisioning: authenticating at the issuer is not the same
/// as being an operator here.
#[tokio::test]
async fn a_valid_token_for_an_unknown_address_creates_nothing() {
    let app = TestApp::spawn().await;
    let token = app.admin_jwt("nobody-subject", "nobody@example.test");

    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(response).await;

    let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admins")
        .fetch_one(&app.pool)
        .await
        .expect("count admins");
    assert_eq!(admins, 0, "a rejected login must not provision an admin");
}

/// A disabled operator loses access immediately — the admin row is re-read on
/// every request rather than trusted for the token's lifetime.
#[tokio::test]
async fn a_disabled_admin_is_refused_without_waiting_for_expiry() {
    let app = TestApp::spawn().await;
    let admin_id = app.seed_admin("ops@example.test", "Ops").await;
    let token = app.admin_jwt("ops-subject", "ops@example.test");

    let before = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");
    assert_eq!(before.status(), 200, "precondition: the token works");

    sqlx::query("UPDATE admins SET disabled = true WHERE id = $1")
        .bind(admin_id)
        .execute(&app.pool)
        .await
        .expect("disable admin");

    // Same token, still unexpired.
    let after = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(after).await;
}

/// First sign-in claims a waiting row, and records the binding so later
/// requests resolve on `(iss, sub)` without consulting email again.
#[tokio::test]
async fn the_first_sign_in_claims_the_admin_row() {
    let app = TestApp::spawn().await;
    let admin_id = app.seed_admin("ops@example.test", "Ops").await;

    let before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM admin_identities WHERE admin_id = $1")
            .bind(admin_id)
            .fetch_one(&app.pool)
            .await
            .expect("count identities");
    assert_eq!(before, 0, "the row starts unclaimed");

    let token = app.admin_jwt("ops-subject", "ops@example.test");
    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 200);

    let subject: String =
        sqlx::query_scalar("SELECT subject FROM admin_identities WHERE admin_id = $1")
            .bind(admin_id)
            .fetch_one(&app.pool)
            .await
            .expect("identity row");
    assert_eq!(subject, "ops-subject", "the sign-in bound this subject");
}

/// Auto-linking is bounded to the *first* identity. A second subject arriving
/// with the same verified address is refused, so a compromised or additional
/// issuer can't attach itself to an established operator.
#[tokio::test]
async fn a_second_subject_cannot_auto_link_by_email_match() {
    let app = TestApp::spawn().await;
    let admin_id = app.seed_admin("ops@example.test", "Ops").await;

    let first = app.admin_jwt("ops-subject", "ops@example.test");
    let ok = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&first)
        .send()
        .await
        .expect("request completes");
    assert_eq!(ok.status(), 200, "precondition: the row is claimed");

    // Same address, different subject — an impostor at the same issuer.
    let second = app.admin_jwt("impostor-subject", "ops@example.test");
    let response = reqwest::Client::new()
        .get(app.url(RESOURCES_PATH))
        .bearer_auth(&second)
        .send()
        .await
        .expect("request completes");
    assert_unauthorized(response).await;

    let identities: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM admin_identities WHERE admin_id = $1")
            .bind(admin_id)
            .fetch_one(&app.pool)
            .await
            .expect("count identities");
    assert_eq!(identities, 1, "no second binding was created");
}

#[tokio::test]
async fn metadata_rejects_a_garbage_bearer_token() {
    let app = TestApp::spawn().await;

    for token in ["sna_not_a_real_key", "not-a-jwt", "a.b.c"] {
        let response = reqwest::Client::new()
            .get(app.url(RESOURCES_PATH))
            .bearer_auth(token)
            .send()
            .await
            .expect("request completes");

        assert_eq!(response.status(), 401, "{token} should be refused");
    }
}
