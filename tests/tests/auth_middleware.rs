//! Coverage for auth middleware credential paths the public sign-in API can't
//! exercise directly: a signed cookie for a token with no session row, a
//! cookie with a bad signature, and the historical hardcoded stub bearer token.
//!
//! Scenarios chain `step_*` calls against one shared `TestApp`; none of the
//! three depends on state left by another, so the order is arbitrary.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, step};
use serde_json::Value;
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
        Some("SESSION_EXPIRED"),
        "a signature that verifies but has no backing row reads as an absent/expired session"
    );
}

async fn step_rejects_a_cookie_with_an_invalid_signature(app: &TestApp) {
    step("rejects_a_cookie_with_an_invalid_signature");
    // `SignedCookieJar` drops a cookie whose HMAC fails to verify, so this is
    // treated identically to sending no cookie at all.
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
        Some("UNAUTHENTICATED"),
        "a signature that fails to verify is treated as no cookie at all"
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
        Some("INVALID_CREDENTIALS")
    );
}

#[tokio::test]
async fn auth_middleware_rejection_paths() {
    let app = TestApp::spawn().await;

    step_rejects_a_correctly_signed_cookie_for_a_token_with_no_session_row(&app).await;
    step_rejects_a_cookie_with_an_invalid_signature(&app).await;
    step_rejects_the_historical_hardcoded_stub_bearer_token(&app).await;
}
