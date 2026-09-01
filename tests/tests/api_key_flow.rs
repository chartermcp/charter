//! Integration tests for `/api/auth/api-key` and the bearer middleware:
//! sign up → mint a key → use it as Bearer → revoke → 401. Every response
//! follows JSON:API (`{ "data": ... }` on success, `{ "errors": [...] }` on
//! failure).
//!
//! Scenarios chain `step_*` calls against one shared `TestApp`. Each step
//! signs up its own user via `unique_email`, so list/DB-state assertions
//! stay scoped to that step's own actor rather than a table-wide count.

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

/// Sign up via cookie session (on the shared `app.client`) and return the
/// freshly minted bearer api-key.
async fn signup_and_mint_key(app: &TestApp) -> (String, String, String) {
    let email = unique_email("ak");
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
    // Plaintext is exposed under `meta.key` (shown once); the primary resource is the api-key row itself.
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

async fn step_mints_authenticates_and_revokes(app: &TestApp) {
    step("mints_authenticates_and_revokes");
    let (email, key, key_id) = signup_and_mint_key(app).await;

    // Fresh client (no cookie reused) proves the key alone authenticates.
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

async fn step_create_requires_authentication(app: &TestApp) {
    step("create_requires_authentication");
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

async fn step_list_only_shows_callers_own_keys(app: &TestApp) {
    step("list_only_shows_callers_own_keys");

    // Signup auto-mints an "Initial key"; the helper mints a second, then we mint a third below.
    drop(signup_and_mint_key(app).await);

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

    let client_b = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("client B");
    let email_b = unique_email("bob");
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
    // count_b is just B's signup-minted "Initial key" — none of A's.
    assert_eq!(count_b, 1, "user B should see only their own initial key");
}

async fn step_revoke_other_users_key_is_forbidden(app: &TestApp) {
    step("revoke_other_users_key_is_forbidden");

    let (_, _key_a, key_id_a) = signup_and_mint_key(app).await;

    let client_b = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .expect("client B");
    let email_b = unique_email("bob");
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

async fn step_whoami_rejects_invalid_bearer(app: &TestApp) {
    step("whoami_rejects_invalid_bearer");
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

async fn step_whoami_rejects_anonymous(app: &TestApp) {
    step("whoami_rejects_anonymous");
    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

async fn step_whoami_accepts_cookie_session(app: &TestApp) {
    step("whoami_accepts_cookie_session");
    let (email, _key, _id) = signup_and_mint_key(app).await;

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
/// label on create, hard delete on revoke.
async fn step_create_and_revoke_db_state(app: &TestApp) {
    step("create_and_revoke_db_state");
    let (email, _key, key_id) = signup_and_mint_key(app).await;
    let key_uuid = Uuid::parse_str(&key_id).unwrap();
    let user_id: Uuid = sqlx::query_scalar("SELECT id FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .expect("user row");

    let row: (Option<Uuid>, Option<Uuid>, Option<String>, bool) = sqlx::query_as(
        "SELECT user_id, service_account_id, name, enabled FROM metadata_api_keys WHERE id = $1",
    )
    .bind(key_uuid)
    .fetch_one(&app.pool)
    .await
    .expect("api-key row exists");
    assert_eq!(row.0, Some(user_id), "key is owned by the caller");
    assert_eq!(
        row.1, None,
        "an HTTP-minted key has no service-account owner"
    );
    assert_eq!(row.2.as_deref(), Some("smoke-test"), "key name persisted");
    assert!(row.3, "freshly minted key is not disabled");

    let revoke = app
        .client
        .delete(app.url(&format!("/api/auth/api-key/{key_id}")))
        .send()
        .await
        .expect("revoke completes");
    assert_eq!(revoke.status(), 200);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE id = $1")
        .bind(key_uuid)
        .fetch_one(&app.pool)
        .await
        .expect("count api keys");
    assert_eq!(remaining, 0, "revoke hard-deletes the api-key row");
}

#[tokio::test]
async fn api_key_flow() {
    let app = TestApp::spawn().await;

    step_mints_authenticates_and_revokes(&app).await;
    step_create_requires_authentication(&app).await;
    step_list_only_shows_callers_own_keys(&app).await;
    step_revoke_other_users_key_is_forbidden(&app).await;
    step_whoami_rejects_invalid_bearer(&app).await;
    step_whoami_rejects_anonymous(&app).await;
    step_whoami_accepts_cookie_session(&app).await;
    step_create_and_revoke_db_state(&app).await;
}
