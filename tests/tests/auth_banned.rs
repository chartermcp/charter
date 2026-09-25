//! Coverage for `users.banned`: the flag was stored and shown on whoami but
//! never checked. An active ban (flag set, expiry null or in the future)
//! fails closed on email sign-in and on cookie/bearer resolution. An expired
//! ban is leftover state and is ignored.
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

use integration_tests::{TestApp, step, unique_email};
use kernel::db::auth::{UpdateUser, Users};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

async fn set_banned(app: &TestApp, user_id: Uuid, banned: bool) {
    Users::new(app.db())
        .update(
            user_id,
            UpdateUser {
                banned: kernel::types::Patch::Set(banned),
                ..Default::default()
            },
        )
        .await
        .expect("update banned")
        .expect("user exists");
}

async fn session_count(app: &TestApp, user_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(app.pg())
        .await
        .expect("count sessions")
}

async fn step_banned_user_cannot_sign_in(app: &TestApp) {
    step("banned_user_cannot_sign_in");

    let email = unique_email("ban-signin");
    let user_id = app
        .signup(&app.client, "Banned User", &email, PASSWORD)
        .await;
    set_banned(app, user_id, true).await;
    let before = session_count(app, user_id).await;

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 403, "an active ban must reject sign-in");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
    assert_eq!(
        session_count(app, user_id).await,
        before,
        "a banned sign-in must not mint a session"
    );
}

async fn step_active_session_is_rejected_after_ban(app: &TestApp) {
    step("active_session_is_rejected_after_ban");

    let email = unique_email("ban-session");
    let client = TestApp::cookie_client();
    let user_id = app
        .signup(&client, "Banned Session", &email, PASSWORD)
        .await;

    let before = client
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("whoami before ban");
    assert_eq!(before.status(), 200, "precondition: session authenticates");

    set_banned(app, user_id, true).await;

    let after = client
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("whoami after ban");
    assert_eq!(
        after.status(),
        403,
        "a session must stop working once the user is banned"
    );
    let body: Value = after.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

async fn step_api_key_is_rejected_after_ban_even_when_cached(app: &TestApp) {
    step("api_key_is_rejected_after_ban_even_when_cached");

    let email = unique_email("ban-key");
    let client = TestApp::cookie_client();
    let user_id = app.signup(&client, "Banned Key", &email, PASSWORD).await;

    let create_key = client
        .post(app.url("/api/auth/api-key"))
        .json(&json!({ "name": "ban-test" }))
        .send()
        .await
        .expect("create-key completes");
    assert_eq!(create_key.status(), 201);
    let body: Value = create_key.json().await.expect("json body");
    let key = body["meta"]["key"]
        .as_str()
        .expect("plaintext key")
        .to_string();

    let bearer = reqwest::Client::new();
    let warm = bearer
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("whoami warms the cache");
    assert_eq!(warm.status(), 200, "precondition: key authenticates");

    set_banned(app, user_id, true).await;

    // Same key as the warm request, so this is a cache hit unless the ban
    // path re-reads the user and evicts. A 200 here would mean the TTL is
    // still papering over the flag.
    let after = bearer
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("whoami after ban");
    assert_eq!(
        after.status(),
        403,
        "a cached api key must stop authenticating once the owner is banned"
    );
    let body: Value = after.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

async fn step_expired_ban_does_not_block_sign_in(app: &TestApp) {
    step("expired_ban_does_not_block_sign_in");

    let email = unique_email("ban-expired");
    let user_id = app
        .signup(&app.client, "Expired Ban", &email, PASSWORD)
        .await;
    sqlx::query(
        "UPDATE metadata_users
         SET banned = true, ban_expires = now() - interval '1 hour'
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(app.pg())
    .await
    .expect("set expired ban");

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        200,
        "a ban whose expiry is in the past is leftover state, not a lock"
    );
}

async fn step_future_ban_expiry_still_blocks_sign_in(app: &TestApp) {
    step("future_ban_expiry_still_blocks_sign_in");

    let email = unique_email("ban-timed");
    let user_id = app.signup(&app.client, "Timed Ban", &email, PASSWORD).await;
    sqlx::query(
        "UPDATE metadata_users
         SET banned = true, ban_expires = now() + interval '1 hour'
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(app.pg())
    .await
    .expect("set timed ban");

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 403);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

#[tokio::test]
async fn users_banned_is_enforced() {
    let app = TestApp::spawn().await;

    step_banned_user_cannot_sign_in(&app).await;
    step_active_session_is_rejected_after_ban(&app).await;
    step_api_key_is_rejected_after_ban_even_when_cached(&app).await;
    step_expired_ban_does_not_block_sign_in(&app).await;
    step_future_ban_expiry_still_blocks_sign_in(&app).await;
}
