//! Integration tests: GET /api/auth/get-session. With a valid cookie the
//! endpoint returns the session plus the user under `included`. Anonymous
//! and expired requests both render `{ "data": null }`; an expired session
//! is purged from the DB as a side effect.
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
use serde_json::Value;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

async fn step_returns_session_and_included_user(app: &TestApp) {
    step("returns_session_and_included_user");

    let client = TestApp::cookie_client();
    let email = format!("sess-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, PASSWORD).await;

    let response = client
        .get(app.url("/api/auth/get-session"))
        .send()
        .await
        .expect("get-session completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], "session");
    assert_eq!(
        body["data"]["relationships"]["user"]["data"]["id"].as_str(),
        Some(user_id.to_string().as_str()),
        "session relates to the signed-in user"
    );
    assert_eq!(body["included"][0]["type"], "user");
    assert_eq!(
        body["included"][0]["id"].as_str(),
        Some(user_id.to_string().as_str())
    );
    assert_eq!(
        body["included"][0]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );

    // DB: the reported session id is a real row owned by the user.
    let session_id = Uuid::parse_str(body["data"]["id"].as_str().expect("data.id")).unwrap();
    let owner: Uuid = sqlx::query_scalar("SELECT user_id FROM metadata_sessions WHERE id = $1")
        .bind(session_id)
        .fetch_one(&app.pool)
        .await
        .expect("session row exists");
    assert_eq!(owner, user_id);
}

async fn step_without_cookie_returns_null(app: &TestApp) {
    step("without_cookie_returns_null");

    // Relative delta rather than an absolute total, since earlier steps in
    // this chain have already created sessions of their own.
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions")
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");

    let response = TestApp::cookie_client()
        .get(app.url("/api/auth/get-session"))
        .send()
        .await
        .expect("get-session completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null(), "anonymous get-session is data:null");

    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions")
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(after, before, "no session row should be implicitly created");
}

async fn step_expired_returns_null_and_purges_row(app: &TestApp) {
    step("expired_returns_null_and_purges_row");

    let client = TestApp::cookie_client();
    let email = format!("exp-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, PASSWORD).await;

    sqlx::query(
        "UPDATE metadata_sessions SET expires_at = now() - interval '1 hour' WHERE user_id = $1",
    )
    .bind(user_id)
    .execute(&app.pool)
    .await
    .expect("expire the session");

    let response = client
        .get(app.url("/api/auth/get-session"))
        .send()
        .await
        .expect("get-session completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null(), "expired session renders data:null");

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("count sessions");
    assert_eq!(remaining, 0, "expired session should be purged");
}

#[tokio::test]
async fn get_session_lifecycle() {
    let app = TestApp::spawn().await;

    step_returns_session_and_included_user(&app).await;
    step_without_cookie_returns_null(&app).await;
    step_expired_returns_null_and_purges_row(&app).await;
}
