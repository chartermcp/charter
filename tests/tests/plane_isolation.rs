//! Neither plane's credentials work on the other.
//!
//! This holds because neither extractor can read the other's credential, not
//! because of a check — which is exactly the kind of thing that breaks quietly
//! when one side is refactored. Hence these tests.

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
use serde_json::json;

const CONTROL_PLANE: &str = "/v1/metadata/resources";
const DATA_PLANE: &str = "/v1/properties";

/// A session cookie is a data-plane credential. The control plane doesn't read
/// cookies at all.
#[tokio::test]
async fn a_session_cookie_cannot_reach_the_control_plane() {
    let app = TestApp::spawn().await;
    app.signup(
        &app.client,
        "User",
        &unique_email("user"),
        "correct-horse-battery-staple",
    )
    .await;

    let response = app
        .client
        .get(app.url(CONTROL_PLANE))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
}

/// An API key is presented the same way an admin token is — as a bearer — which
/// makes this the case most worth pinning.
#[tokio::test]
async fn an_api_key_cannot_reach_the_control_plane() {
    let app = TestApp::spawn().await;
    app.signup(
        &app.client,
        "User",
        &unique_email("user"),
        "correct-horse-battery-staple",
    )
    .await;

    let body: serde_json::Value = app
        .client
        .post(app.url("/api/auth/api-key"))
        .json(&json!({ "name": "probe" }))
        .send()
        .await
        .expect("create key")
        .json()
        .await
        .expect("json");
    let key = body["meta"]["key"].as_str().expect("plaintext key");

    let response = reqwest::Client::new()
        .get(app.url(CONTROL_PLANE))
        .bearer_auth(key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
}

/// The mirror image: an operator's token is not a data-plane identity, so it
/// resolves to anonymous — and a resource that forbids anonymous access says no.
#[tokio::test]
async fn an_admin_token_cannot_reach_the_data_plane() {
    let app = TestApp::spawn_with_homes_registry().await;
    let token = app.admin_token("ops@example.test").await;

    let response = reqwest::Client::new()
        .get(app.url(DATA_PLANE))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        401,
        "an admin token must not authenticate against the data plane"
    );
}

/// And it confers no data-plane role either: even a resource that *does* allow
/// anonymous access treats the operator as anonymous, not as an admin.
#[tokio::test]
async fn an_admin_token_grants_no_data_plane_role() {
    let app = TestApp::spawn().await;
    let token = app.admin_token("ops@example.test").await;
    let account_id = app.create_service_account("probe", "agent").await;
    app.register_owner_scoped_resource("notes", "agent", "id", account_id)
        .await;

    let response = reqwest::Client::new()
        .get(app.url("/v1/notes"))
        .bearer_auth(&token)
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        401,
        "an admin token carries no data-plane role"
    );
}

/// Both planes are reachable at once, with the right credential for each — the
/// isolation is about credentials, not about one plane blocking the other.
#[tokio::test]
async fn each_plane_works_with_its_own_credential() {
    let app = TestApp::spawn_with_homes_registry().await;

    let admin = app.admin_client().await;
    let control = admin
        .get(app.url(CONTROL_PLANE))
        .send()
        .await
        .expect("control-plane request");
    assert_eq!(control.status(), 200);

    let account_id = app.create_service_account("reader", "agent").await;
    let key = app.service_account_key(account_id).await;
    let data = reqwest::Client::new()
        .get(app.url(DATA_PLANE))
        .bearer_auth(&key)
        .send()
        .await
        .expect("data-plane request");
    assert_eq!(data.status(), 200);
}
