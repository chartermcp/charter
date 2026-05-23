//! Integration test: POST /api/auth/sign-up/email — full outside-in flow.
//!
//! Exercises HTTP request → handler → Postgres write → cookie response. Copy
//! this as a template for new tests.

use nido_integration_tests::TestApp;
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn sign_up_email_creates_user_and_sets_session_cookie() {
    // Arrange
    let app = TestApp::spawn().await;
    let email = format!("alice-{}@example.test", Uuid::new_v4());

    // Act
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice Example",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .expect("request completes");

    // Assert
    assert_eq!(response.status(), 200, "expected 200 OK");

    let has_session_cookie = response
        .cookies()
        .any(|c| c.name() == "snaapi_auth_session_token");
    assert!(
        has_session_cookie,
        "Set-Cookie should include snaapi_auth_session_token"
    );

    let body: serde_json::Value = response.json().await.expect("json body");
    assert!(body["token"].as_str().is_some(), "response has session token");
    assert_eq!(body["user"]["email"].as_str(), Some(email.as_str()));

    let row: (String, bool) =
        sqlx::query_as(r#"SELECT email, "emailVerified" FROM "user" WHERE email = $1"#)
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .expect("user row exists");
    assert_eq!(row.0, email);
    assert!(!row.1, "email should not be verified on signup");
}
