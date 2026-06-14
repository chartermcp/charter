//! Integration tests for `/api/auth/api-key` and the bearer middleware:
//! sign up → mint a key → use it as Bearer → revoke → 401.
//!
//! Every response (success and error) follows JSON:API:
//! - success: `{ "data": { type, id, attributes }, "meta"? }`
//! - error:   `{ "errors": [{ status, code, title, detail }] }`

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

/// Sign up via cookie session and return the freshly minted bearer api-key.
async fn signup_and_mint_key(app: &TestApp) -> (String, String, String) {
    let email = format!("ak-{}@example.test", Uuid::new_v4());
    let password = "correct-horse-battery-staple";

    let signup = app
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
    assert_eq!(signup.status(), 200, "signup should succeed");

    let create_key = app
        .client
        .post(app.url("/api/auth/api-key"))
        .json(&json!({ "name": "smoke-test" }))
        .send()
        .await
        .expect("create-key completes");
    assert_eq!(create_key.status(), 201, "create-key should be 201 Created");
    let body: Value = create_key.json().await.expect("json body");
    // JSON:API: plaintext is exposed under `meta.key` (shown once); the
    // primary resource is the api-key row itself.
    assert_eq!(body["data"]["type"], json!("apiKey"));
    let key = body["meta"]["key"]
        .as_str()
        .expect("response carries plaintext key in meta")
        .to_string();
    let key_id = body["data"]["id"]
        .as_str()
        .expect("response carries key id")
        .to_string();
    assert!(key.starts_with("sna_"), "key prefix");

    (email, key, key_id)
}

#[tokio::test]
async fn api_key_mints_authenticates_and_revokes() {
    let app = TestApp::spawn().await;
    let (email, key, key_id) = signup_and_mint_key(&app).await;

    // Bearer call lands on /whoami via the api-key path (no cookie reused —
    // build a fresh reqwest client to prove the key alone authenticates).
    let bearer_client = reqwest::Client::new();
    let whoami = bearer_client
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("whoami request");
    assert_eq!(whoami.status(), 200, "bearer whoami should be 200");
    let body: Value = whoami.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"));
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );

    // Revoke through the cookie session that minted it.
    let revoke = app
        .client
        .delete(app.url(&format!("/api/auth/api-key/{key_id}")))
        .send()
        .await
        .expect("revoke completes");
    assert_eq!(revoke.status(), 200);
    let body: Value = revoke.json().await.expect("json body");
    assert!(body["data"].is_null(), "DELETE returns data:null");
    assert_eq!(body["meta"]["success"], json!(true));

    // Same bearer now rejected — cache invalidation should be immediate.
    let after = bearer_client
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("whoami after revoke");
    assert_eq!(after.status(), 401, "revoked key must not authenticate");
    let body: Value = after.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("INVALID_CREDENTIALS")
    );
}

#[tokio::test]
async fn api_key_create_requires_authentication() {
    let app = TestApp::spawn().await;

    // No cookie, no bearer.
    let anon = reqwest::Client::new();
    let response = anon
        .post(app.url("/api/auth/api-key"))
        .json(&json!({ "name": "nope" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401, "anonymous create must be 401");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

#[tokio::test]
async fn api_key_list_only_shows_callers_own_keys() {
    let app = TestApp::spawn().await;

    // User A: signup auto-mints an "Initial key", helper mints one more,
    // then we explicitly mint a third.
    drop(signup_and_mint_key(&app).await);

    drop(
        app.client
            .post(app.url("/api/auth/api-key"))
            .json(&json!({ "name": "second" }))
            .send()
            .await
            .expect("second create-key"),
    );

    let list_a = app
        .client
        .get(app.url("/api/auth/api-key"))
        .send()
        .await
        .expect("list-A completes");
    assert_eq!(list_a.status(), 200);
    let body_a: Value = list_a.json().await.expect("json body");
    let count_a = body_a["data"].as_array().expect("data is an array").len();
    assert_eq!(count_a, 3, "user A should see all of their keys");

    // User B: separate client (no shared cookies), separate signup.
    let client_b = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("client B");
    let email_b = format!("bob-{}@example.test", Uuid::new_v4());
    client_b
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Bob Example",
            "email": email_b,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .expect("B signup");

    let list_b = client_b
        .get(app.url("/api/auth/api-key"))
        .send()
        .await
        .expect("list-B completes");
    let body_b: Value = list_b.json().await.expect("json body");
    let count_b = body_b["data"].as_array().expect("data is an array").len();
    // B sees only their signup-minted "Initial key" — none of A's.
    assert_eq!(count_b, 1, "user B should see only their own initial key");
}

#[tokio::test]
async fn api_key_revoke_other_users_key_is_forbidden() {
    let app = TestApp::spawn().await;

    // User A mints a key.
    let (_, _key_a, key_id_a) = signup_and_mint_key(&app).await;

    // User B signs in on a separate client.
    let client_b = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("client B");
    let email_b = format!("bob-{}@example.test", Uuid::new_v4());
    client_b
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Bob Example",
            "email": email_b,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .expect("B signup");

    let response = client_b
        .delete(app.url(&format!("/api/auth/api-key/{key_id_a}")))
        .send()
        .await
        .expect("B revoke A's key");

    assert_eq!(response.status(), 403, "B may not revoke A's keys");
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));
}

#[tokio::test]
async fn whoami_rejects_invalid_bearer() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .bearer_auth("sna_not_a_real_key")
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

#[tokio::test]
async fn whoami_rejects_anonymous() {
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

#[tokio::test]
async fn whoami_accepts_cookie_session() {
    let app = TestApp::spawn().await;
    let (email, _key, _id) = signup_and_mint_key(&app).await;

    // Reuse the app's cookie-bearing client.
    let response = app
        .client
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"));
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );
}

/// Create then revoke an api-key, asserting the DB row directly: ownership +
/// label on create, and a hard delete (row gone) on revoke.
#[tokio::test]
async fn api_key_create_and_revoke_db_state() {
    let app = TestApp::spawn().await;
    let (email, _key, key_id) = signup_and_mint_key(&app).await;
    let key_uuid = Uuid::parse_str(&key_id).unwrap();
    let user_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .expect("user row");

    // Created row: owned by the caller, named, and not disabled.
    let row: (Uuid, Option<String>, Option<bool>) =
        sqlx::query_as("SELECT reference_id, name, enabled FROM api_keys WHERE id = $1")
            .bind(key_uuid)
            .fetch_one(&app.pool)
            .await
            .expect("api-key row exists");
    assert_eq!(row.0, user_id, "key is owned by the caller");
    assert_eq!(row.1.as_deref(), Some("smoke-test"), "key name persisted");
    assert_ne!(row.2, Some(false), "freshly minted key is not disabled");

    // Revoke is a hard delete.
    let revoke = app
        .client
        .delete(app.url(&format!("/api/auth/api-key/{key_id}")))
        .send()
        .await
        .expect("revoke completes");
    assert_eq!(revoke.status(), 200);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_keys WHERE id = $1")
        .bind(key_uuid)
        .fetch_one(&app.pool)
        .await
        .expect("count api keys");
    assert_eq!(remaining, 0, "revoke hard-deletes the api-key row");
}
