//! Integration tests: POST /api/auth/sign-out. Deletion is token-scoped, so
//! it never touches other users' sessions. A request with no session is a
//! 200 no-op.
//!
//! Steps chain against one shared `TestApp` so a single Postgres testcontainer
//! covers the whole lifecycle.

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

async fn total_session_count(app: &TestApp) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM metadata_sessions")
        .fetch_one(&app.pool)
        .await
        .expect("count sessions")
}

async fn step_deletes_session_row_and_clears_cookie(app: &TestApp) {
    step("deletes_session_row_and_clears_cookie");

    let client = TestApp::cookie_client();
    let email = format!("out-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, PASSWORD).await;
    let token: String =
        sqlx::query_scalar("SELECT token FROM metadata_sessions WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("session row exists pre-signout");

    let response = client
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("sign-out completes");

    assert_eq!(response.status(), 200);
    let cleared = response
        .cookies()
        .find(|c| c.name() == "charter_auth_session_token")
        .is_some_and(|c| c.value().is_empty());
    assert!(cleared, "sign-out should clear the session cookie");
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null(), "sign-out returns data:null");
    assert_eq!(body["meta"]["success"], json!(true));

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions WHERE token = $1")
            .bind(&token)
            .fetch_one(&app.pool)
            .await
            .expect("count sessions");
    assert_eq!(remaining, 0, "the signed-out session row must be deleted");
}

async fn step_without_session_is_noop(app: &TestApp) {
    step("without_session_is_noop");

    // Relative delta rather than an absolute total, since earlier steps in
    // this chain have already created and deleted sessions of their own.
    let before = total_session_count(app).await;

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("sign-out completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null());
    assert_eq!(body["meta"]["success"], json!(true));

    let after = total_session_count(app).await;
    assert_eq!(
        after, before,
        "no session should have been created or touched"
    );
}

async fn step_only_deletes_callers_session(app: &TestApp) {
    step("only_deletes_callers_session");

    let client_a = TestApp::cookie_client();
    let email_a = format!("a-{}@example.test", Uuid::new_v4());
    let user_a = app.signup(&client_a, "Alice", &email_a, PASSWORD).await;

    let client_b = TestApp::cookie_client();
    let email_b = format!("b-{}@example.test", Uuid::new_v4());
    let user_b = app.signup(&client_b, "Bob", &email_b, PASSWORD).await;

    let response = client_a
        .post(app.url("/api/auth/sign-out"))
        .send()
        .await
        .expect("A sign-out completes");
    assert_eq!(response.status(), 200);

    let a_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
            .bind(user_a)
            .fetch_one(&app.pool)
            .await
            .expect("count A sessions");
    assert_eq!(a_sessions, 0, "A's session should be deleted");
    let b_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
            .bind(user_b)
            .fetch_one(&app.pool)
            .await
            .expect("count B sessions");
    assert_eq!(b_sessions, 1, "B's session must remain intact");
}

#[tokio::test]
async fn sign_out_lifecycle() {
    let app = TestApp::spawn().await;

    step_deletes_session_row_and_clears_cookie(&app).await;
    step_without_session_is_noop(&app).await;
    step_only_deletes_callers_session(&app).await;
}
