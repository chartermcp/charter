//! Integration tests for `POST /api/auth/token` — password → api-key
//! exchange with brute-force throttling. JSON:API success/error shapes.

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

async fn signup(app: &TestApp, password: &str) -> String {
    let email = format!("tok-{}@example.test", Uuid::new_v4());
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice Example",
            "email": email,
            "password": password,
        }))
        .send()
        .await
        .expect("signup completes");
    assert_eq!(response.status(), 200, "signup should succeed");
    email
}

#[tokio::test]
async fn token_exchange_succeeds_with_correct_password() {
    let app = TestApp::spawn().await;
    let password = "correct-horse-battery-staple";
    let email = signup(&app, password).await;

    let anon = reqwest::Client::new();
    let response = anon
        .post(app.url("/api/auth/token"))
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("token request");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    // JSON:API: api-key resource under `data`, plaintext token + user info in
    // `meta`.
    assert_eq!(body["data"]["type"], json!("apiKey"));
    let key = body["meta"]["token"]
        .as_str()
        .expect("plaintext token in meta");
    assert!(key.starts_with("sna_"), "token should be a Charter api-key");
    assert_eq!(body["meta"]["user"]["email"].as_str(), Some(email.as_str()));

    // Sanity: the new key authenticates against /whoami.
    let whoami = anon
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(key)
        .send()
        .await
        .expect("whoami");
    assert_eq!(whoami.status(), 200);
}

#[tokio::test]
async fn token_exchange_rejects_wrong_password() {
    let app = TestApp::spawn().await;
    let email = signup(&app, "correct-horse-battery-staple").await;

    let response = reqwest::Client::new()
        .post(app.url("/api/auth/token"))
        .json(&json!({ "email": email, "password": "wrong" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("INVALID_CREDENTIALS")
    );
}

#[tokio::test]
async fn token_exchange_rejects_missing_fields() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .post(app.url("/api/auth/token"))
        .json(&json!({ "email": "", "password": "" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("BAD_REQUEST"));
}

#[tokio::test]
async fn token_exchange_throttles_after_repeated_failures() {
    let app = TestApp::spawn().await;
    let email = signup(&app, "correct-horse-battery-staple").await;

    let anon = reqwest::Client::new();
    let wrong = json!({ "email": email, "password": "wrong" });

    // 5 failures consume the window.
    for attempt in 1..=5 {
        let response = anon
            .post(app.url("/api/auth/token"))
            .header("x-forwarded-for", "203.0.113.7")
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

    // 6th attempt — even with the *correct* password — must be rate-limited
    // because the throttle is pre-check.
    let response = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", "203.0.113.7")
        .json(&json!({ "email": email, "password": "correct-horse-battery-staple" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 429, "expected 429 Too Many Requests");

    let retry_after = response.headers().get("retry-after").cloned();
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("RATE_LIMITED"));
    let retry_after = retry_after.expect("Retry-After header present");
    let secs: u64 = retry_after
        .to_str()
        .unwrap()
        .parse()
        .expect("Retry-After is an integer");
    assert!(
        (1..=15 * 60).contains(&secs),
        "Retry-After should be within the throttle window, got {secs}"
    );

    // A different IP is not throttled.
    let other_ip = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", "198.51.100.42")
        .json(&json!({ "email": email, "password": "wrong" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(other_ip.status(), 401, "different IP starts a fresh bucket");
}

#[tokio::test]
async fn token_exchange_records_and_clears_throttle_rows() {
    let app = TestApp::spawn().await;
    let password = "correct-horse-battery-staple";
    let email = signup(&app, password).await;
    let ip = "203.0.113.55";
    let anon = reqwest::Client::new();

    // Three failures (under the 5-per-window limit) accrue a counter.
    for _ in 0..3 {
        let response = anon
            .post(app.url("/api/auth/token"))
            .header("x-forwarded-for", ip)
            .json(&json!({ "email": email, "password": "wrong" }))
            .send()
            .await
            .expect("request completes");
        assert_eq!(response.status(), 401);
    }
    let count: i32 = sqlx::query_scalar("SELECT count FROM token_throttles WHERE ip = $1")
        .bind(ip)
        .fetch_one(&app.pool)
        .await
        .expect("throttle row recorded");
    assert_eq!(count, 3, "each failure increments the throttle counter");

    // A successful exchange clears the counter for that (scope, ip).
    let ok = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", ip)
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(ok.status(), 200);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM token_throttles WHERE ip = $1")
        .bind(ip)
        .fetch_one(&app.pool)
        .await
        .expect("count throttle rows");
    assert_eq!(remaining, 0, "successful exchange clears the throttle row");
}
