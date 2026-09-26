//! Integration tests: POST /api/auth/sign-in/email — password sign-in.
//! Asserts the HTTP/JSON:API contract AND DB side effects: success mints
//! exactly one new `sessions` row, failure mints none, and unknown email vs.
//! wrong password are indistinguishable (no account enumeration).
//!
//! Steps chain against one shared `TestApp` so a single Postgres testcontainer
//! covers the whole lifecycle. Extractor-level rejection (missing password) is
//! pure logic and unit-tested next to the handler in
//! `crates/server/src/handlers/auth/sign_in.rs`.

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
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

async fn session_count(app: &TestApp, user_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(app.pg())
        .await
        .expect("count sessions")
}

// `created_at` defaults to `now()`, which does not move inside the test
// transaction, so the later insert is the one with the higher ctid.
async fn latest_session_expires_soon(app: &TestApp, user_id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT expires_at < now() + interval '70 minutes'
         FROM metadata_sessions WHERE user_id = $1
         ORDER BY created_at DESC, ctid DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_one(app.pg())
    .await
    .expect("latest session ttl check")
}

async fn latest_session_expires_in_about_a_day(app: &TestApp, user_id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT expires_at > now() + interval '23 hours'
            AND expires_at < now() + interval '25 hours'
         FROM metadata_sessions WHERE user_id = $1
         ORDER BY created_at DESC, ctid DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_one(app.pg())
    .await
    .expect("latest session ttl check")
}

async fn step_succeeds_and_creates_session_row(app: &TestApp) {
    step("succeeds_and_creates_session_row");

    // Sign in on a SEPARATE fresh client so we can assert the Set-Cookie from
    // this request without the signup client's existing jar in the way.
    let email = format!("signin-{}@example.test", Uuid::new_v4());
    let user_id = app
        .signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;
    let before = session_count(app, user_id).await;

    let client = TestApp::cookie_client();
    let response = client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("sign-in completes");

    assert_eq!(response.status(), 200, "expected 200 OK");
    let has_cookie = response
        .cookies()
        .any(|c| c.name() == "charter_auth_session_token");
    assert!(has_cookie, "sign-in should set the session cookie");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"));
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );
    assert_eq!(body["meta"]["redirect"], json!(false));
    assert!(body["meta"]["session"].is_object(), "meta carries session");
    assert!(
        body["meta"]["token"].is_null(),
        "session token must not be duplicated in JSON"
    );
    assert!(
        body["meta"]["session"]["token"].is_null(),
        "session row must not include the credential"
    );

    // DB side effect: new session row owned by the user, expiring in the future.
    let row: (Uuid, bool) = sqlx::query_as(
        "SELECT user_id, expires_at > now() FROM metadata_sessions
         WHERE user_id = $1 ORDER BY created_at DESC, ctid DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_one(app.pg())
    .await
    .expect("session row for the issued token");
    assert_eq!(row.0, user_id, "session belongs to the signed-in user");
    assert!(row.1, "session expires in the future");
    assert_eq!(
        session_count(app, user_id).await,
        before + 1,
        "exactly one new session minted"
    );
}

async fn step_remember_me_false_uses_long_ttl(app: &TestApp) {
    step("remember_me_false_uses_long_ttl");

    // The harness sets `session_ttl` to 1h; `rememberMe: false` overrides it to
    // a 24h transient session — expiry *further* out than a default sign-in's.
    let email = format!("ttl-{}@example.test", Uuid::new_v4());
    let user_id = app
        .signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;

    let default_client = TestApp::cookie_client();
    let default_resp = default_client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("default sign-in");
    assert_eq!(default_resp.status(), 200);
    let default_body: Value = default_resp.json().await.expect("json");
    assert!(default_body["meta"]["token"].is_null());
    assert!(
        latest_session_expires_soon(app, user_id).await,
        "default session should expire within ~1h"
    );

    let remember_client = TestApp::cookie_client();
    let remember_resp = remember_client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD, "rememberMe": false }))
        .send()
        .await
        .expect("rememberMe sign-in");
    assert_eq!(remember_resp.status(), 200);
    let remember_body: Value = remember_resp.json().await.expect("json");
    assert!(remember_body["meta"]["token"].is_null());
    assert!(
        latest_session_expires_in_about_a_day(app, user_id).await,
        "rememberMe:false session should expire in ~24h"
    );
}

async fn step_rejects_wrong_password(app: &TestApp) {
    step("rejects_wrong_password");

    let email = format!("wrongpw-{}@example.test", Uuid::new_v4());
    let user_id = app
        .signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;
    let before = session_count(app, user_id).await;

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": "not-the-password" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials")
    );
    assert_eq!(
        session_count(app, user_id).await,
        before,
        "failed sign-in must not create a session"
    );
}

async fn step_rejects_unknown_email_without_enumeration(app: &TestApp) {
    step("rejects_unknown_email_without_enumeration");

    let email = format!("ghost-{}@example.test", Uuid::new_v4());

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("request completes");

    // Identical envelope to a wrong-password rejection.
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_credentials")
    );
    let lower = serde_json::to_string(&body).unwrap().to_lowercase();
    assert!(
        !lower.contains("not found") && !lower.contains("unknown") && !lower.contains("no such"),
        "response must not reveal that the account is absent, got {body}"
    );

    // DB: the account genuinely does not exist.
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(app.pg())
        .await
        .expect("count users");
    assert_eq!(users, 0, "no user row should exist for the unknown email");
}

async fn step_throttles_after_repeated_failures(app: &TestApp) {
    step("throttles_after_repeated_failures");

    let email = format!("throttle-{}@example.test", Uuid::new_v4());
    app.signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;

    let anon = TestApp::cookie_client();
    let wrong = json!({ "email": email, "password": "wrong" });

    // 5 failures consume the window (the harness trusts the loopback peer,
    // so `X-Forwarded-For` still simulates a distinct source IP here).
    for attempt in 1..=5 {
        let response = anon
            .post(app.url("/api/auth/sign-in/email"))
            .header("x-forwarded-for", "203.0.113.9")
            .json(&wrong)
            .send()
            .await
            .expect("request completes");
        assert_eq!(
            response.status(),
            401,
            "attempt {attempt}: should be 401 INVALID_CREDENTIALS"
        );
    }

    // 6th attempt is rate-limited even with the correct password: the
    // throttle is a pre-check, before any password verification runs.
    let response = anon
        .post(app.url("/api/auth/sign-in/email"))
        .header("x-forwarded-for", "203.0.113.9")
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 429, "expected 429 Too Many Requests");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("rate_limited"));

    // A second source IP does NOT get a fresh budget: the per-email global
    // bucket already used its 5 attempts, so this is still throttled.
    let other_ip = anon
        .post(app.url("/api/auth/sign-in/email"))
        .header("x-forwarded-for", "198.51.100.77")
        .json(&wrong)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        other_ip.status(),
        429,
        "the global per-email bucket caps attempts across rotated IPs"
    );
}

async fn step_echoes_callback_url(app: &TestApp) {
    step("echoes_callback_url");

    let email = format!("cb-{}@example.test", Uuid::new_v4());
    app.signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;
    let callback = format!("{}/landing", app.base_url);

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD, "callbackURL": callback }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["meta"]["url"].as_str(), Some(callback.as_str()));
    assert_eq!(body["meta"]["redirect"], json!(false));
}

#[tokio::test]
async fn sign_in_email_lifecycle() {
    let app = TestApp::spawn().await;

    step_succeeds_and_creates_session_row(&app).await;
    step_remember_me_false_uses_long_ttl(&app).await;
    step_rejects_wrong_password(&app).await;
    step_rejects_unknown_email_without_enumeration(&app).await;
    step_echoes_callback_url(&app).await;
    // Throttle-accruing step runs last: it exhausts the bucket for its own
    // unique email, so ordering it after the other steps avoids poisoning them.
    step_throttles_after_repeated_failures(&app).await;
}
