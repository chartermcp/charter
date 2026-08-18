//! Integration tests for `POST /api/auth/token` — password → api-key
//! exchange with brute-force throttling. JSON:API success/error shapes.
//!
//! Scenarios chain `step_*` calls against one shared `TestApp`. The throttle
//! bucket is scoped per-`(scope, ip)` where `scope = "token:{email}"`, plus a
//! global `(scope, "*")` bucket capping attempts across all IPs, so every
//! step signs up its own address; the two throttle-accruing steps run last
//! and delta-assert only their own `(scope, ip)` row, never a table-wide
//! count.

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

async fn signup(app: &TestApp, email: &str, password: &str) {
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
}

async fn step_succeeds_with_correct_password(app: &TestApp) {
    step("succeeds_with_correct_password");
    let password = "correct-horse-battery-staple";
    let email = unique_email("tok-ok");
    signup(app, &email, password).await;

    let anon = reqwest::Client::new();
    let response = anon
        .post(app.url("/api/auth/token"))
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("token request");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    // JSON:API: api-key resource under `data`, plaintext token + user info in `meta`.
    assert_eq!(body["data"]["type"], json!("apiKey"));
    let key = body["meta"]["token"]
        .as_str()
        .expect("plaintext token in meta");
    assert!(key.starts_with("sna_"), "token should be a Charter api-key");
    assert_eq!(body["meta"]["user"]["email"].as_str(), Some(email.as_str()));

    let whoami = anon
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(key)
        .send()
        .await
        .expect("whoami");
    assert_eq!(whoami.status(), 200);
}

async fn step_rejects_wrong_password(app: &TestApp) {
    step("rejects_wrong_password");
    let email = unique_email("tok-wrong");
    signup(app, &email, "correct-horse-battery-staple").await;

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

async fn step_throttles_after_repeated_failures(app: &TestApp) {
    step("throttles_after_repeated_failures");
    let password = "correct-horse-battery-staple";
    let email = unique_email("tok-throttle");
    signup(app, &email, password).await;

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

    // 6th attempt is rate-limited even with the correct password: the throttle is pre-check.
    let response = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", "203.0.113.7")
        .json(&json!({ "email": email, "password": password }))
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

    // A second source IP does NOT get a fresh budget: the per-email global
    // bucket (across all IPs) already used its 5 attempts, so a rotated IP
    // is still throttled — this is what stops brute-forcing via IP rotation.
    let other_ip = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", "198.51.100.42")
        .json(&json!({ "email": email, "password": "wrong" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        other_ip.status(),
        429,
        "the global per-email bucket caps attempts across rotated IPs"
    );
}

async fn step_records_and_clears_throttle_rows(app: &TestApp) {
    step("records_and_clears_throttle_rows");
    let password = "correct-horse-battery-staple";
    let email = unique_email("tok-clear");
    signup(app, &email, password).await;
    let scope = format!("token:{email}");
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
    let count: i32 =
        sqlx::query_scalar("SELECT count FROM token_throttles WHERE scope = $1 AND ip = $2")
            .bind(&scope)
            .bind(ip)
            .fetch_one(&app.pool)
            .await
            .expect("throttle row recorded");
    assert_eq!(count, 3, "each failure increments the throttle counter");

    let ok = anon
        .post(app.url("/api/auth/token"))
        .header("x-forwarded-for", ip)
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(ok.status(), 200);
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM token_throttles WHERE scope = $1 AND ip = $2")
            .bind(&scope)
            .bind(ip)
            .fetch_one(&app.pool)
            .await
            .expect("count throttle rows");
    assert_eq!(remaining, 0, "successful exchange clears the throttle row");
}

#[tokio::test]
async fn token_exchange() {
    let app = TestApp::spawn().await;

    step_succeeds_with_correct_password(&app).await;
    step_rejects_wrong_password(&app).await;
    // Throttle-accruing steps run last: each uses its own unique email, but
    // keep them after the non-throttling steps so a bug that leaked a bucket
    // across scopes would show up here rather than poisoning earlier steps.
    step_throttles_after_repeated_failures(&app).await;
    step_records_and_clears_throttle_rows(&app).await;
}
