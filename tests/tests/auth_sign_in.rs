//! Integration tests: POST /api/auth/sign-in/email — password sign-in.
//!
//! Asserts the HTTP/JSON:API contract AND the database side effects: a
//! successful sign-in mints exactly one new `sessions` row; a failed sign-in
//! mints none. Unknown email and wrong password are indistinguishable (no
//! account enumeration).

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

const PASSWORD: &str = "correct-horse-battery-staple";

/// Count the live `sessions` rows for a user.
async fn session_count(app: &TestApp, user_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions")
}

#[tokio::test]
async fn sign_in_email_succeeds_and_creates_session_row() {
    // Arrange — create the user on the app's own client (gets one session),
    // then sign in on a SEPARATE fresh client so the new session is the only
    // one we inspect via `meta.token`.
    let app = TestApp::spawn().await;
    let email = format!("signin-{}@example.test", Uuid::new_v4());
    let user_id = app
        .signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;
    let before = session_count(&app, user_id).await;

    // Act
    let client = TestApp::cookie_client();
    let response = client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("sign-in completes");

    // Assert — HTTP/JSON:API contract.
    assert_eq!(response.status(), 200, "expected 200 OK");
    let has_cookie = response
        .cookies()
        .any(|c| c.name() == "snaapi_auth_session_token");
    assert!(has_cookie, "sign-in should set the session cookie");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"));
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );
    assert_eq!(body["meta"]["redirect"], json!(false));
    assert!(body["meta"]["session"].is_object(), "meta carries session");
    let token = body["meta"]["token"].as_str().expect("meta.token");

    // Assert — DB side effect: the new session row exists, is owned by the
    // user, expires in the future, and the count went up by exactly one.
    let row: (Uuid, bool) =
        sqlx::query_as("SELECT user_id, expires_at > now() FROM sessions WHERE token = $1")
            .bind(token)
            .fetch_one(&app.pool)
            .await
            .expect("session row for the issued token");
    assert_eq!(row.0, user_id, "session belongs to the signed-in user");
    assert!(row.1, "session expires in the future");
    assert_eq!(
        session_count(&app, user_id).await,
        before + 1,
        "exactly one new session minted"
    );
}

#[tokio::test]
async fn sign_in_email_remember_me_false_uses_long_ttl() {
    // The harness sets `session_ttl` to 1h; `rememberMe: false` overrides that
    // to a 24h transient session, so its expiry is *further* out than a default
    // sign-in's. Assert both windows.
    let app = TestApp::spawn().await;
    let email = format!("ttl-{}@example.test", Uuid::new_v4());
    app.signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;

    // Default sign-in → ~1h expiry.
    let default_client = TestApp::cookie_client();
    let default_resp = default_client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("default sign-in");
    let default_body: Value = default_resp.json().await.expect("json");
    let default_token = default_body["meta"]["token"].as_str().expect("token");
    let default_short: bool = sqlx::query_scalar(
        "SELECT expires_at < now() + interval '70 minutes' FROM sessions WHERE token = $1",
    )
    .bind(default_token)
    .fetch_one(&app.pool)
    .await
    .expect("default ttl check");
    assert!(default_short, "default session should expire within ~1h");

    // rememberMe:false → ~24h expiry.
    let remember_client = TestApp::cookie_client();
    let remember_resp = remember_client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD, "rememberMe": false }))
        .send()
        .await
        .expect("rememberMe sign-in");
    let remember_body: Value = remember_resp.json().await.expect("json");
    let remember_token = remember_body["meta"]["token"].as_str().expect("token");
    let in_window: bool = sqlx::query_scalar(
        "SELECT expires_at > now() + interval '23 hours'
            AND expires_at < now() + interval '25 hours'
         FROM sessions WHERE token = $1",
    )
    .bind(remember_token)
    .fetch_one(&app.pool)
    .await
    .expect("remember ttl check");
    assert!(in_window, "rememberMe:false session should expire in ~24h");
}

#[tokio::test]
async fn sign_in_email_rejects_wrong_password() {
    let app = TestApp::spawn().await;
    let email = format!("wrongpw-{}@example.test", Uuid::new_v4());
    let user_id = app
        .signup(&app.client, "Alice Example", &email, PASSWORD)
        .await;
    let before = session_count(&app, user_id).await;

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
        Some("INVALID_CREDENTIALS")
    );
    // No session minted on a failed sign-in.
    assert_eq!(
        session_count(&app, user_id).await,
        before,
        "failed sign-in must not create a session"
    );
}

#[tokio::test]
async fn sign_in_email_rejects_unknown_email_without_enumeration() {
    let app = TestApp::spawn().await;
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
        Some("INVALID_CREDENTIALS")
    );
    let lower = serde_json::to_string(&body).unwrap().to_lowercase();
    assert!(
        !lower.contains("not found") && !lower.contains("unknown") && !lower.contains("no such"),
        "response must not reveal that the account is absent, got {body}"
    );

    // DB: the account genuinely does not exist.
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .expect("count users");
    assert_eq!(users, 0, "no user row should exist for the unknown email");
}

#[tokio::test]
async fn sign_in_email_rejects_missing_fields() {
    let app = TestApp::spawn().await;

    // Valid JSON but missing `password` → the `JsonBody` extractor rejects it
    // before the handler runs.
    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": "alice@example.test" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_JSON"));
}

#[tokio::test]
async fn sign_in_email_echoes_callback_url() {
    let app = TestApp::spawn().await;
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
