//! `/api/admin/dev-token` and `/api/admin/whoami`: the dev-only password
//! login and the control-plane identity check it feeds.
//!
//! Scenarios chain `step_*` calls against one shared `TestApp` so a single
//! Postgres testcontainer covers the whole lifecycle.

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

/// Same address as `email` but with alternating characters upper-cased —
/// lets a step seed a mixed-case address while still logging in lower-case.
fn mixed_case(email: &str) -> String {
    email
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i % 2 == 0 {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect()
}

async fn step_a_correct_password_mints_a_usable_token(app: &TestApp) {
    step("a_correct_password_mints_a_usable_token");
    let email = unique_email("ops");
    seed_admin_with_password(app, &email).await;

    let response = post_dev_token(app, &email, PASSWORD).await;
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
async fn step_the_minted_token_claims_its_own_admin_row(app: &TestApp) {
    step("the_minted_token_claims_its_own_admin_row");
    let email = unique_email("ops");
    seed_admin_with_password(app, &email).await;

    let body: Value = post_dev_token(app, &email, PASSWORD)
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
    assert_eq!(whoami["data"]["attributes"]["email"], email);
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
async fn step_every_credential_failure_looks_the_same(app: &TestApp) {
    step("every_credential_failure_looks_the_same");
    let email = unique_email("ops");
    seed_admin_with_password(app, &email).await;
    // An OIDC-only operator: exists, but has no password to check.
    let oidc_email = unique_email("oidc-only");
    app.seed_admin(&oidc_email, "Oidc Only").await;
    let unknown_email = unique_email("nobody");

    for (case, addr, password) in [
        ("wrong password", email.as_str(), "not-the-password"),
        ("unknown address", unknown_email.as_str(), PASSWORD),
        ("no password set", oidc_email.as_str(), PASSWORD),
    ] {
        let response = post_dev_token(app, addr, password).await;
        assert_eq!(response.status(), 401, "case: {case}");

        let body: Value = response.json().await.expect("json body");
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some("INVALID_CREDENTIALS"),
            "case: {case}"
        );
    }
}

async fn step_a_disabled_admin_cannot_mint_a_token(app: &TestApp) {
    step("a_disabled_admin_cannot_mint_a_token");
    let email = unique_email("ops");
    seed_admin_with_password(app, &email).await;

    sqlx::query("UPDATE admins SET disabled = true WHERE lower(email) = lower($1)")
        .bind(&email)
        .execute(&app.pool)
        .await
        .expect("disable admin");

    let response = post_dev_token(app, &email, PASSWORD).await;
    assert_eq!(response.status(), 401);
}

/// Email lookup is case-insensitive, matching `idx_admins_email`. Without this
/// an operator could be locked out by their own mail client's capitalization.
async fn step_the_login_is_case_insensitive_on_email(app: &TestApp) {
    step("the_login_is_case_insensitive_on_email");
    let email = unique_email("ops");
    seed_admin_with_password(app, &mixed_case(&email)).await;

    let response = post_dev_token(app, &email, PASSWORD).await;
    assert_eq!(response.status(), 200);
}

async fn step_whoami_requires_a_control_plane_token(app: &TestApp) {
    step("whoami_requires_a_control_plane_token");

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
async fn step_whoami_rejects_a_data_plane_key(app: &TestApp) {
    step("whoami_rejects_a_data_plane_key");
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

/// Throttling is checked *before* argon2, so a locked-out attacker can't keep
/// spending the server's hashing budget. Runs last: it's the only step that
/// leaves throttle state mutated for its address.
async fn step_repeated_failures_are_throttled(app: &TestApp) {
    step("repeated_failures_are_throttled");
    let email = unique_email("ops");
    seed_admin_with_password(app, &email).await;

    for attempt in 1..=5 {
        let response = post_dev_token(app, &email, "wrong").await;
        assert_eq!(response.status(), 401, "attempt {attempt} should be 401");
    }

    let throttled = post_dev_token(app, &email, "wrong").await;
    assert_eq!(throttled.status(), 429, "the sixth attempt is throttled");
    assert!(
        throttled.headers().contains_key("retry-after"),
        "a 429 must say when to retry"
    );

    // And the lockout holds even once the password is right — otherwise it
    // would only be slowing down the wrong guesses, not the attack.
    let correct = post_dev_token(app, &email, PASSWORD).await;
    assert_eq!(correct.status(), 429);
}

#[tokio::test]
async fn admin_dev_token_lifecycle() {
    let app = TestApp::spawn().await;

    step_a_correct_password_mints_a_usable_token(&app).await;
    step_the_minted_token_claims_its_own_admin_row(&app).await;
    step_every_credential_failure_looks_the_same(&app).await;
    step_a_disabled_admin_cannot_mint_a_token(&app).await;
    step_the_login_is_case_insensitive_on_email(&app).await;
    step_whoami_requires_a_control_plane_token(&app).await;
    step_whoami_rejects_a_data_plane_key(&app).await;
    step_repeated_failures_are_throttled(&app).await;
}
