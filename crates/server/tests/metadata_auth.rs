//! Integration tests for `require_admin` on the `/v1/metadata` registry +
//! `ledger` planes, served by `server` (US-006).
//!
//! Contract under test (mirrors `tests/tests/metadata_auth.rs`, which asserts
//! the same for the `api` crate):
//!   - every metadata route requires authentication (cookie session or
//!     `Authorization: Bearer <api-key>`);
//!   - the authenticated user's `role` must equal `AuthConfig.admin_role`
//!     (default `"admin"`).
//!
//! Error envelopes follow `api`'s JSON:API convention: lowercase `code`
//! (`"unauthorized"` / `"forbidden"`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

mod common;

use serde_json::Value;
use tokio::net::TcpListener;

use common::{
    COOKIE_KEY, mint_api_key, mint_session, seed_user, set_role, signed_session_cookie, start_db,
};

const RESOURCES_PATH: &str = "/v1/metadata/resources";
const LEDGER_PATH: &str = "/v1/metadata/ledger";

/// Boot the real server router plus the gated registry plane
/// (`require_setup` + `require_admin`), signed with the test cookie key.
async fn spawn_server(pool: &sqlx::PgPool) -> String {
    let state = server::AppState::with_cookie_key(pool.clone(), COOKIE_KEY);
    let app = server::router(state.clone()).merge(server::registry_router(state));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });
    format!("http://{address}")
}

#[tokio::test]
async fn metadata_rejects_anonymous_with_401() {
    let test_db = start_db().await;
    let base = spawn_server(&test_db.pool).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 401);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

#[tokio::test]
async fn metadata_rejects_non_admin_cookie_with_403() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    // Default role is "user" — not admin.
    let user_id = seed_user(pool).await;
    let token = mint_session(pool, user_id).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .header("Cookie", signed_session_cookie(&token))
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 403);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

#[tokio::test]
async fn metadata_rejects_non_admin_bearer_with_403() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    let user_id = seed_user(pool).await;
    let key = mint_api_key(pool, user_id).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 403);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}

#[tokio::test]
async fn metadata_rejects_invalid_bearer_with_401() {
    let test_db = start_db().await;
    let base = spawn_server(&test_db.pool).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .bearer_auth("sna_not_a_real_key")
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 401);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

#[tokio::test]
async fn metadata_admin_cookie_can_list_resources() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    let user_id = seed_user(pool).await;
    set_role(pool, user_id, "admin").await;
    let token = mint_session(pool, user_id).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .header("Cookie", signed_session_cookie(&token))
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

#[tokio::test]
async fn metadata_admin_bearer_can_list_resources() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    let user_id = seed_user(pool).await;
    set_role(pool, user_id, "admin").await;
    let key = mint_api_key(pool, user_id).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}{RESOURCES_PATH}"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.expect("json body");
    assert!(body["data"].is_array(), "list returns a data array");
}

#[tokio::test]
async fn metadata_admin_bearer_can_create_resource() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    let user_id = seed_user(pool).await;
    set_role(pool, user_id, "admin").await;
    let key = mint_api_key(pool, user_id).await;

    let resp = reqwest::Client::new()
        .post(format!("{base}{RESOURCES_PATH}"))
        .bearer_auth(&key)
        .json(&serde_json::json!({ "name": "widgets" }))
        .send()
        .await
        .expect("request completes");

    assert_eq!(resp.status(), 201);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(body["data"]["type"], serde_json::json!("resources"));
    assert_eq!(
        body["data"]["attributes"]["name"],
        serde_json::json!("widgets")
    );
}

// The `ledger` plane shares the same `require_setup` + `require_admin` guards.
#[tokio::test]
async fn ledger_plane_is_admin_gated() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    // Anonymous → 401.
    let anon = reqwest::Client::new()
        .get(format!("{base}{LEDGER_PATH}"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(anon.status(), 401);
    let body: Value = anon.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));

    // Admin bearer → 200.
    let user_id = seed_user(pool).await;
    set_role(pool, user_id, "admin").await;
    let key = mint_api_key(pool, user_id).await;
    let admin = reqwest::Client::new()
        .get(format!("{base}{LEDGER_PATH}"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(admin.status(), 200);
    let body: Value = admin.json().await.expect("json body");
    assert!(body["data"].is_array(), "ledger list returns a data array");
}
