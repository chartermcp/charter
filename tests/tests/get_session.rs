//! Integration tests: GET /api/auth/get-session.
//!
//! With a valid cookie the endpoint returns the session as the primary resource
//! plus the user under `included`. Anonymous and expired requests both render
//! `{ "data": null }`; an expired session is purged from the DB as a side
//! effect.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use serde_json::Value;
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

#[tokio::test]
async fn get_session_returns_session_and_included_user() {
    let app = TestApp::spawn().await;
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
    let owner: Uuid = sqlx::query_scalar("SELECT user_id FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_one(&app.pool)
        .await
        .expect("session row exists");
    assert_eq!(owner, user_id);
}

#[tokio::test]
async fn get_session_without_cookie_returns_null() {
    let app = TestApp::spawn().await;

    let response = TestApp::cookie_client()
        .get(app.url("/api/auth/get-session"))
        .send()
        .await
        .expect("get-session completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert!(body["data"].is_null(), "anonymous get-session is data:null");

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions")
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(total, 0, "no session row should be implicitly created");
}

#[tokio::test]
async fn get_session_expired_returns_null_and_purges_row() {
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("exp-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, PASSWORD).await;

    // Force the session into the past.
    sqlx::query("UPDATE sessions SET expires_at = now() - interval '1 hour' WHERE user_id = $1")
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

    // The expired row is purged on read.
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(remaining, 0, "expired session should be purged");
}
