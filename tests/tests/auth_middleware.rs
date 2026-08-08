//! Coverage for auth middleware credential handling the public sign-in API
//! can't exercise directly: a correctly-signed cookie for a never-issued
//! token, a cookie with an invalid signature, and the historical hardcoded
//! stub bearer token. All three must 401 — distinct from the "well-formed
//! but unknown API key" case in `api_key_flow.rs`. Reached through
//! `/api/auth/whoami`, the generic auth probe other TestApp-suite tests use.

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
use serde_json::Value;
use uuid::Uuid;

#[tokio::test]
async fn rejects_a_correctly_signed_cookie_for_a_token_with_no_session_row() {
    // Signs a token with the middleware's key but never creates a matching
    // `sessions` row — something a real sign-in can't produce. Isolates the
    // DB-lookup half of session auth: signature verifies, but `resolve_cookie`
    // finds no row and maps that to `SESSION_EXPIRED`.
    let app = TestApp::spawn().await;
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

#[tokio::test]
async fn rejects_a_cookie_with_an_invalid_signature() {
    // Any value that isn't a valid signed cookie proves the same thing:
    // `SignedCookieJar` drops a cookie whose HMAC fails, same as no cookie.
    let app = TestApp::spawn().await;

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

#[tokio::test]
async fn rejects_the_historical_hardcoded_stub_bearer_token() {
    // Regression guard: the middleware once accepted a literal "123456" stub
    // bearer token during early development.
    let app = TestApp::spawn().await;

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
