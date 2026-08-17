//! Neither plane's credentials work on the other.
//!
//! This holds because neither extractor can read the other's credential, not
//! because of a check — which is exactly the kind of thing that breaks quietly
//! when one side is refactored. Hence these tests.
//!
//! Chained onto one `TestApp::spawn_with_homes_registry()` so a single
//! Postgres testcontainer covers every combination.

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

const CONTROL_PLANE: &str = "/v1/metadata/resources";
const DATA_PLANE: &str = "/v1/properties";

// A session cookie is a data-plane credential. The control plane doesn't read
// cookies at all.
async fn step_a_session_cookie_cannot_reach_the_control_plane(app: &TestApp) {
    step("a_session_cookie_cannot_reach_the_control_plane");
    let client = TestApp::cookie_client();
    app.signup(
        &client,
        "User",
        &unique_email("user"),
        "correct-horse-battery-staple",
    )
    .await;

    let response = client
        .get(app.url(CONTROL_PLANE))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
}

// An API key is presented the same way an admin token is — as a bearer — which
// makes this the case most worth pinning.
async fn step_an_api_key_cannot_reach_the_control_plane(app: &TestApp) {
    step("an_api_key_cannot_reach_the_control_plane");
    let client = TestApp::cookie_client();
    app.signup(
        &client,
        "User",
        &unique_email("user"),
        "correct-horse-battery-staple",
    )
    .await;

    let body: Value = client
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

// The mirror image: an operator's token is not a data-plane identity, so it
// resolves to anonymous — and a resource that forbids anonymous access says no.
async fn step_an_admin_token_cannot_reach_the_data_plane(app: &TestApp) {
    step("an_admin_token_cannot_reach_the_data_plane");
    let token = app.admin_token(&unique_email("ops-data-plane")).await;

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

// And it confers no data-plane role either: even a resource that *does* allow
// anonymous access treats the operator as anonymous, not as an admin.
//
// `notes` is never requested anywhere else in this scenario, so the
// `ResourceCache` is cold when it's registered straight into the DB here.
async fn step_an_admin_token_grants_no_data_plane_role(app: &TestApp) {
    step("an_admin_token_grants_no_data_plane_role");
    let token = app.admin_token(&unique_email("ops-no-role")).await;
    let account_id = app
        .create_service_account("plane-isolation-notes-owner", "agent")
        .await;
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

// A service account key is a data-plane credential; the control plane only
// trusts admin JWTs, so even a key with the literal role `admin` is refused.
async fn step_a_service_account_key_cannot_reach_the_control_plane(app: &TestApp) {
    step("a_service_account_key_cannot_reach_the_control_plane");
    let account_id = app
        .create_service_account("plane-isolation-control-plane-probe", "admin")
        .await;
    let key = app.service_account_key(account_id).await;

    let response = reqwest::Client::new()
        .get(app.url(CONTROL_PLANE))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

// Both planes are reachable at once, with the right credential for each — the
// isolation is about credentials, not about one plane blocking the other.
async fn step_each_plane_works_with_its_own_credential(app: &TestApp) {
    step("each_plane_works_with_its_own_credential");
    let admin = app.admin_client().await;
    let control = admin
        .get(app.url(CONTROL_PLANE))
        .send()
        .await
        .expect("control-plane request");
    assert_eq!(control.status(), 200);

    let account_id = app
        .create_service_account("plane-isolation-reader", "agent")
        .await;
    let key = app.service_account_key(account_id).await;
    let data = reqwest::Client::new()
        .get(app.url(DATA_PLANE))
        .bearer_auth(&key)
        .send()
        .await
        .expect("data-plane request");
    assert_eq!(data.status(), 200);
}

#[tokio::test]
async fn plane_isolation() {
    let app = TestApp::spawn_with_homes_registry().await;

    step_a_session_cookie_cannot_reach_the_control_plane(&app).await;
    step_an_api_key_cannot_reach_the_control_plane(&app).await;
    step_an_admin_token_cannot_reach_the_data_plane(&app).await;
    step_an_admin_token_grants_no_data_plane_role(&app).await;
    step_a_service_account_key_cannot_reach_the_control_plane(&app).await;
    step_each_plane_works_with_its_own_credential(&app).await;
}
