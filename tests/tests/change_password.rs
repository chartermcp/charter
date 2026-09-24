//! Integration tests: POST /api/auth/change-password.
//!
//! The password policy is validated *before* the auth check, so a weak new
//! password is a 422 even for an unauthenticated request.
//!
//! Scenarios chain `step_*` calls against one shared `TestApp`; each step
//! signs up its own user via `unique_email` so the `sessions`/`accounts`
//! assertions (scoped to that step's `user_id`) can't see another step's rows.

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
use uuid::Uuid;

const OLD_PW: &str = "correct-horse-battery-staple";
const NEW_PW: &str = "an-entirely-different-passphrase";

/// The credential (`provider_id='credential'`) password hash for a user.
async fn credential_hash(app: &TestApp, user_id: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT password FROM metadata_accounts WHERE user_id = $1 AND provider_id = 'credential'",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .expect("credential row exists")
}

async fn session_count(app: &TestApp, user_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions")
}

async fn step_updates_hash_and_reuses_session(app: &TestApp) {
    step("updates_hash_and_reuses_session");
    let client = TestApp::cookie_client();
    let email = unique_email("cp");
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(app, user_id).await;
    let before = session_count(app, user_id).await;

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
        body["meta"]["token"].is_null(),
        "session token must not be duplicated in JSON"
    );

    let new_hash = credential_hash(app, user_id).await;
    assert_ne!(new_hash, old_hash, "password hash should change");
    assert!(!new_hash.is_empty(), "new hash is non-empty");

    assert_eq!(
        session_count(app, user_id).await,
        before,
        "change-password must not mint a new session"
    );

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

async fn step_revokes_other_sessions(app: &TestApp) {
    step("revokes_other_sessions");

    // client1 creates the user (session #1) and is the caller.
    let client1 = TestApp::cookie_client();
    let email = unique_email("rev");
    let user_id = app.signup(&client1, "Alice Example", &email, OLD_PW).await;

    for _ in 0..2 {
        let resp = TestApp::cookie_client()
            .post(app.url("/api/auth/sign-in/email"))
            .json(&json!({ "email": email, "password": OLD_PW }))
            .send()
            .await
            .expect("extra sign-in");
        assert_eq!(resp.status(), 200);
    }
    assert_eq!(session_count(app, user_id).await, 3, "three live sessions");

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
    assert!(body["meta"]["token"].is_null());

    assert_eq!(
        session_count(app, user_id).await,
        1,
        "only the caller's session should remain"
    );

    // The surviving session is the caller's: get-session still works for client1.
    let surviving = client1
        .get(app.url("/api/auth/get-session"))
        .send()
        .await
        .expect("get-session completes");
    assert_eq!(surviving.status(), 200);
    let surviving_body: Value = surviving.json().await.expect("json body");
    let surviving_id =
        Uuid::parse_str(surviving_body["data"]["id"].as_str().expect("data.id")).unwrap();
    let db_id: Uuid = sqlx::query_scalar("SELECT id FROM metadata_sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("the surviving session");
    assert_eq!(
        db_id, surviving_id,
        "the surviving session is the caller's own"
    );
}

async fn step_keeps_other_sessions_when_flag_absent(app: &TestApp) {
    step("keeps_other_sessions_when_flag_absent");

    let client1 = TestApp::cookie_client();
    let email = unique_email("keep");
    let user_id = app.signup(&client1, "Alice Example", &email, OLD_PW).await;
    for _ in 0..2 {
        TestApp::cookie_client()
            .post(app.url("/api/auth/sign-in/email"))
            .json(&json!({ "email": email, "password": OLD_PW }))
            .send()
            .await
            .expect("extra sign-in");
    }
    assert_eq!(session_count(app, user_id).await, 3);

    let response = client1
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");
    assert_eq!(response.status(), 200);

    assert_eq!(
        session_count(app, user_id).await,
        3,
        "all sessions remain when revokeOtherSessions is absent"
    );
}

async fn step_rejects_wrong_current_password(app: &TestApp) {
    step("rejects_wrong_current_password");
    let client = TestApp::cookie_client();
    let email = unique_email("wrong");
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(app, user_id).await;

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
        Some("invalid_credentials")
    );
    assert_eq!(
        credential_hash(app, user_id).await,
        old_hash,
        "hash must be unchanged after a failed verification"
    );
}

async fn step_throttles_after_repeated_wrong_current_password(app: &TestApp) {
    step("throttles_after_repeated_wrong_current_password");
    let client = TestApp::cookie_client();
    let email = unique_email("cpthrottle");
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(app, user_id).await;

    let wrong = json!({ "currentPassword": "not-the-password", "newPassword": NEW_PW });

    // 5 failures consume the window (the harness trusts the loopback peer,
    // so `X-Forwarded-For` still simulates a distinct source IP here).
    for attempt in 1..=5 {
        let response = client
            .post(app.url("/api/auth/change-password"))
            .header("x-forwarded-for", "203.0.113.44")
            .json(&wrong)
            .send()
            .await
            .expect("change-password completes");
        assert_eq!(
            response.status(),
            401,
            "attempt {attempt}: should be 401 INVALID_CREDENTIALS"
        );
    }

    // 6th attempt is rate-limited even with the *correct* current password:
    // the throttle is a pre-check, before argon2 verification ever runs.
    let response = client
        .post(app.url("/api/auth/change-password"))
        .header("x-forwarded-for", "203.0.113.44")
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");
    assert_eq!(response.status(), 429, "expected 429 Too Many Requests");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("rate_limited"));

    assert_eq!(
        credential_hash(app, user_id).await,
        old_hash,
        "hash must be unchanged while throttled"
    );
}

async fn step_rejects_weak_new_password(app: &TestApp) {
    step("rejects_weak_new_password");
    let client = TestApp::cookie_client();
    let email = unique_email("weak");
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(app, user_id).await;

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
        credential_hash(app, user_id).await,
        old_hash,
        "hash must be unchanged when validation fails"
    );
}

async fn step_requires_authentication(app: &TestApp) {
    step("requires_authentication");

    // No cookie; new password must still be valid to get past the policy
    // check (which runs first) and reach the auth check.
    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/change-password"))
        .json(&json!({ "currentPassword": OLD_PW, "newPassword": NEW_PW }))
        .send()
        .await
        .expect("change-password completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthenticated"));
}

async fn step_rejects_expired_session(app: &TestApp) {
    step("rejects_expired_session");
    let client = TestApp::cookie_client();
    let email = unique_email("cpexp");
    let user_id = app.signup(&client, "Alice Example", &email, OLD_PW).await;
    let old_hash = credential_hash(app, user_id).await;

    sqlx::query(
        "UPDATE metadata_sessions SET expires_at = now() - interval '1 hour' WHERE user_id = $1",
    )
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
    assert_eq!(body["errors"][0]["code"].as_str(), Some("session_expired"));

    let remaining = session_count(app, user_id).await;
    assert_eq!(remaining, 0, "expired session should be purged");
    assert_eq!(credential_hash(app, user_id).await, old_hash);
}

#[tokio::test]
async fn change_password() {
    let app = TestApp::spawn().await;

    step_updates_hash_and_reuses_session(&app).await;
    step_revokes_other_sessions(&app).await;
    step_keeps_other_sessions_when_flag_absent(&app).await;
    step_rejects_wrong_current_password(&app).await;
    step_rejects_weak_new_password(&app).await;
    step_requires_authentication(&app).await;
    step_rejects_expired_session(&app).await;
    // Throttle-accruing step runs last: it exhausts the bucket for its own
    // unique user, so ordering it after the other steps avoids poisoning them.
    step_throttles_after_repeated_wrong_current_password(&app).await;
}
