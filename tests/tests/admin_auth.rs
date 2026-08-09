//! The `/api/admin` surface: the dev-only password login and `whoami`.
//!
//! `POST /api/admin/dev-token` exists only because a dev issuer is wired in.
//! On a production server there is no such route to attack — see
//! `handlers::admin::router`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::TestApp;
use serde_json::{Value, json};

const DEV_TOKEN_PATH: &str = "/api/admin/dev-token";
const WHOAMI_PATH: &str = "/api/admin/whoami";
const PASSWORD: &str = "correct-horse-battery-staple";

async fn seed_admin_with_password(app: &TestApp, email: &str) {
    app.seed_admin_with_password(email, "Ops", PASSWORD).await;
}

async fn post_dev_token(app: &TestApp, email: &str, password: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(app.url(DEV_TOKEN_PATH))
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("dev-token request completes")
}

#[tokio::test]
async fn a_correct_password_mints_a_usable_token() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "ops@example.test").await;

    let response = post_dev_token(&app, "ops@example.test", PASSWORD).await;
    assert_eq!(response.status(), 200);

    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], "adminToken");
    let token = body["meta"]["token"].as_str().expect("token in meta");

    // The proof it's a real credential: it opens the control plane.
    let gated = reqwest::Client::new()
        .get(app.url("/v1/metadata/resources"))
        .bearer_auth(token)
        .send()
        .await
        .expect("request completes");
    assert_eq!(gated.status(), 200);
}

/// The minted token self-links: `sub` is the admin's own id, so first use binds
/// the identity back to exactly the row that authenticated.
#[tokio::test]
async fn the_minted_token_claims_its_own_admin_row() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "ops@example.test").await;

    let body: Value = post_dev_token(&app, "ops@example.test", PASSWORD)
        .await
        .json()
        .await
        .expect("json body");
    let token = body["meta"]["token"].as_str().expect("token").to_owned();

    let whoami: Value = reqwest::Client::new()
        .get(app.url(WHOAMI_PATH))
        .bearer_auth(&token)
        .send()
        .await
        .expect("whoami completes")
        .json()
        .await
        .expect("json body");

    assert_eq!(whoami["data"]["type"], "admin");
    assert_eq!(whoami["data"]["attributes"]["email"], "ops@example.test");
    assert_eq!(whoami["data"]["attributes"]["issuer"], "charter-dev");

    let admin_id = whoami["data"]["id"].as_str().expect("admin id");
    let subject: String =
        sqlx::query_scalar("SELECT subject FROM admin_identities WHERE admin_id = $1::uuid")
            .bind(uuid::Uuid::parse_str(admin_id).expect("uuid"))
            .fetch_one(&app.pool)
            .await
            .expect("identity row");
    assert_eq!(subject, admin_id, "sub is the admin's own id");
}

/// Wrong password, unknown address, and an admin with no password set all
/// produce the same 401 — none of them should be distinguishable.
#[tokio::test]
async fn every_credential_failure_looks_the_same() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "ops@example.test").await;
    // An OIDC-only operator: exists, but has no password to check.
    app.seed_admin("oidc-only@example.test", "Oidc Only").await;

    for (case, email, password) in [
        ("wrong password", "ops@example.test", "not-the-password"),
        ("unknown address", "nobody@example.test", PASSWORD),
        ("no password set", "oidc-only@example.test", PASSWORD),
    ] {
        let response = post_dev_token(&app, email, password).await;
        assert_eq!(response.status(), 401, "case: {case}");

        let body: Value = response.json().await.expect("json body");
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some("INVALID_CREDENTIALS"),
            "case: {case}"
        );
    }
}

#[tokio::test]
async fn a_disabled_admin_cannot_mint_a_token() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "ops@example.test").await;

    sqlx::query("UPDATE admins SET disabled = true WHERE lower(email) = 'ops@example.test'")
        .execute(&app.pool)
        .await
        .expect("disable admin");

    let response = post_dev_token(&app, "ops@example.test", PASSWORD).await;
    assert_eq!(response.status(), 401);
}

/// Throttling is checked *before* argon2, so a locked-out attacker can't keep
/// spending the server's hashing budget.
#[tokio::test]
async fn repeated_failures_are_throttled() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "ops@example.test").await;

    for attempt in 1..=5 {
        let response = post_dev_token(&app, "ops@example.test", "wrong").await;
        assert_eq!(response.status(), 401, "attempt {attempt} should be 401");
    }

    let throttled = post_dev_token(&app, "ops@example.test", "wrong").await;
    assert_eq!(throttled.status(), 429, "the sixth attempt is throttled");
    assert!(
        throttled.headers().contains_key("retry-after"),
        "a 429 must say when to retry"
    );

    // And the lockout holds even once the password is right — otherwise it
    // would only be slowing down the wrong guesses, not the attack.
    let correct = post_dev_token(&app, "ops@example.test", PASSWORD).await;
    assert_eq!(correct.status(), 429);
}

/// Email lookup is case-insensitive, matching `idx_admins_email`. Without this
/// an operator could be locked out by their own mail client's capitalization.
#[tokio::test]
async fn the_login_is_case_insensitive_on_email() {
    let app = TestApp::spawn().await;
    seed_admin_with_password(&app, "Ops@Example.Test").await;

    let response = post_dev_token(&app, "ops@example.test", PASSWORD).await;
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn whoami_requires_a_control_plane_token() {
    let app = TestApp::spawn().await;

    let anonymous = reqwest::Client::new()
        .get(app.url(WHOAMI_PATH))
        .send()
        .await
        .expect("request completes");
    assert_eq!(anonymous.status(), 401);

    let body: Value = anonymous.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

/// A data-plane key must not satisfy `whoami` either — it's `AdminPrincipal`
/// gated like every other control-plane route.
#[tokio::test]
async fn whoami_rejects_a_data_plane_key() {
    let app = TestApp::spawn().await;
    let account_id = app.create_service_account("probe", "admin").await;
    let key = app.service_account_key(account_id).await;

    let response = reqwest::Client::new()
        .get(app.url(WHOAMI_PATH))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
}

/// A malformed body is a 400, distinct from a credential failure — this is a
/// client bug, not a security check.
#[tokio::test]
async fn a_malformed_body_is_a_bad_request() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .post(app.url(DEV_TOKEN_PATH))
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 400);
}
