//! Integration tests: POST /api/auth/sign-out.
//!
//! Asserts the session row is deleted (token-scoped, so it never touches other
//! users' sessions) and the cookie is cleared. A request with no session is a
//! 200 no-op.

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

#[tokio::test]
async fn sign_out_deletes_session_row_and_clears_cookie() {
    // Arrange — sign a user up on a fresh client and grab their session token.
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("out-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, PASSWORD).await;
    let token: String = sqlx::query_scalar("SELECT token FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("session row exists pre-signout");

    // Act
    let response = client
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("sign-out completes");

    // Assert — HTTP contract.
    assert_eq!(response.status(), 200);
    let cleared = response
        .cookies()
        .find(|c| c.name() == "snaapi_auth_session_token")
        .is_some_and(|c| c.value().is_empty());
    assert!(cleared, "sign-out should clear the session cookie");
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null(), "sign-out returns data:null");
    assert_eq!(body["meta"]["success"], json!(true));

    // Assert — the session row is gone.
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE token = $1")
        .bind(&token)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(remaining, 0, "the signed-out session row must be deleted");
}

#[tokio::test]
async fn sign_out_without_session_is_noop() {
    let app = TestApp::spawn().await;

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("sign-out completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null());
    assert_eq!(body["meta"]["success"], json!(true));

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions")
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(total, 0, "no session should have been created or touched");
}

#[tokio::test]
async fn sign_out_only_deletes_callers_session() {
    let app = TestApp::spawn().await;

    let client_a = TestApp::cookie_client();
    let email_a = format!("a-{}@example.test", Uuid::new_v4());
    let user_a = app.signup(&client_a, "Alice", &email_a, PASSWORD).await;

    let client_b = TestApp::cookie_client();
    let email_b = format!("b-{}@example.test", Uuid::new_v4());
    let user_b = app.signup(&client_b, "Bob", &email_b, PASSWORD).await;

    // A signs out.
    let response = client_a
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("A sign-out completes");
    assert_eq!(response.status(), 200);

    // A's session gone, B's untouched.
    let a_sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_a)
        .fetch_one(&app.pool)
        .await
        .expect("count A sessions");
    assert_eq!(a_sessions, 0, "A's session should be deleted");
    let b_sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_b)
        .fetch_one(&app.pool)
        .await
        .expect("count B sessions");
    assert_eq!(b_sessions, 1, "B's session must remain intact");
}
