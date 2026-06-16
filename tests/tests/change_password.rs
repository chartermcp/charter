//! Integration tests: POST /api/auth/change-password.
//!
//! Asserts the credential hash actually changes (old password stops working,
//! new one works), that the caller's session token is reused (not rotated),
//! and that `revokeOtherSessions` deletes every session except the caller's.
//! The password policy is validated *before* the auth check, so a weak new
//! password is a 422 even for an unauthenticated request.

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

const OLD_PW: &str = "correct-horse-battery-staple";
const NEW_PW: &str = "an-entirely-different-passphrase";

/// The credential (`provider_id='credential'`) password hash for a user.
async fn credential_hash(app: &TestApp, user_id: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT password FROM accounts WHERE user_id = $1 AND provider_id = 'credential'",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .expect("credential row exists")
}

async fn session_count(app: &TestApp, user_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions")
}

#[tokio::test]
async fn change_password_updates_hash_and_reuses_session() {
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("cp-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(&app, user_id).await;
    let before = session_count(&app, user_id).await;

    let response = client
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"));
    assert_eq!(
        body["data"]["id"].as_str(),
        Some(user_id.to_string().as_str())
    );
    assert!(
        body["meta"]["token"].as_str().is_some(),
        "meta carries token"
    );

    // DB: the hash changed and is non-empty.
    let new_hash = credential_hash(&app, user_id).await;
    assert_ne!(new_hash, old_hash, "password hash should change");
    assert!(!new_hash.is_empty(), "new hash is non-empty");

    // The session is reused, not rotated.
    assert_eq!(
        session_count(&app, user_id).await,
        before,
        "change-password must not mint a new session"
    );

    // Functional proof: new password signs in, old one is rejected.
    let new_ok = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": NEW_PW }))
        .send()
        .await
        .expect("sign-in with new pw");
    assert_eq!(new_ok.status(), 200, "new password should work");
    let old_bad = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": OLD_PW }))
        .send()
        .await
        .expect("sign-in with old pw");
    assert_eq!(old_bad.status(), 401, "old password should be rejected");
}

#[tokio::test]
async fn change_password_revokes_other_sessions() {
    let app = TestApp::spawn().await;

    // client1 creates the user (session #1) and is the caller.
    let client1 = TestApp::cookie_client();
    let email = format!("rev-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client1, "Alice Example", &email, OLD_PW).await;

    // Two more sessions via the sign-in endpoint on fresh clients.
    for _ in 0..2 {
        let resp = TestApp::cookie_client()
            .post(app.url("/api/auth/sign-in/email"))
            .json(&json!({ "email": email, "password": OLD_PW }))
            .send()
            .await
            .expect("extra sign-in");
        assert_eq!(resp.status(), 200);
    }
    assert_eq!(session_count(&app, user_id).await, 3, "three live sessions");

    // client1 changes its password and revokes the others.
    let response = client1
        .post(app.url("/api/auth/change-password"))
        .json(&json!({
            "currentPassword": OLD_PW,
            "newPassword": NEW_PW,
            "revokeOtherSessions": true,
        }))
        .send()
        .await
        .expect("change-password completes");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    let surviving_token = body["meta"]["token"]
        .as_str()
        .expect("meta.token")
        .to_owned();

    // Exactly the caller's session survives.
    assert_eq!(
        session_count(&app, user_id).await,
        1,
        "only the caller's session should remain"
    );
    let db_token: String = sqlx::query_scalar("SELECT token FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("the surviving session");
    assert_eq!(
        db_token, surviving_token,
        "the surviving session is the caller's own"
    );
}

#[tokio::test]
async fn change_password_keeps_other_sessions_when_flag_absent() {
    let app = TestApp::spawn().await;

    let client1 = TestApp::cookie_client();
    let email = format!("keep-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client1, "Alice Example", &email, OLD_PW).await;
    for _ in 0..2 {
        TestApp::cookie_client()
            .post(app.url("/api/auth/sign-in/email"))
            .json(&json!({ "email": email, "password": OLD_PW }))
            .send()
            .await
            .expect("extra sign-in");
    }
    assert_eq!(session_count(&app, user_id).await, 3);

    let response = client1
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");
    assert_eq!(response.status(), 200);

    assert_eq!(
        session_count(&app, user_id).await,
        3,
        "all sessions remain when revokeOtherSessions is absent"
    );
}

#[tokio::test]
async fn change_password_rejects_wrong_current_password() {
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("wrong-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(&app, user_id).await;

    let response = client
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": "not-the-password", "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("INVALID_CREDENTIALS")
    );
    assert_eq!(
        credential_hash(&app, user_id).await,
        old_hash,
        "hash must be unchanged after a failed verification"
    );
}

#[tokio::test]
async fn change_password_rejects_weak_new_password() {
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("weak-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(&app, user_id).await;

    let response = client
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": "short" }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/newPassword")
    );
    assert_eq!(
        credential_hash(&app, user_id).await,
        old_hash,
        "hash must be unchanged when validation fails"
    );
}

#[tokio::test]
async fn change_password_requires_authentication() {
    let app = TestApp::spawn().await;

    // No cookie. A VALID new password is required so we get past the policy
    // check (which runs first) and reach the auth check.
    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

#[tokio::test]
async fn change_password_rejects_expired_session() {
    let app = TestApp::spawn().await;
    let client = TestApp::cookie_client();
    let email = format!("cpexp-{}@example.test", Uuid::new_v4());
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(&app, user_id).await;

    sqlx::query("UPDATE sessions SET expires_at = now() - interval '1 hour' WHERE user_id = $1")
        .bind(user_id)
        .execute(&app.pool)
        .await
        .expect("expire the session");

    let response = client
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("SESSION_EXPIRED"));

    // Expired session purged; hash untouched.
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(remaining, 0, "expired session should be purged");
    assert_eq!(credential_hash(&app, user_id).await, old_hash);
}
