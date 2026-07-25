//! Proves the real authentication middleware (US-001): a valid bearer API key
//! and a valid signed session cookie both resolve to a principal (200), while
//! absent, malformed, and invalid credentials are rejected (401). No hardcoded
//! token is accepted.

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

use std::sync::Arc;

use db::Database;
use serde_json::json;
use tokio::net::TcpListener;

use common::{
    COOKIE_KEY, FieldSpec, PermSpec, mint_api_key, mint_session, register_resource, seed_user,
    signed_session_cookie, start_db,
};

/// Boot the real server router against `pool`, registering an enabled,
/// non-anonymous `widgets` resource with one seeded row, and return its base
/// URL.
async fn spawn_server(pool: &sqlx::PgPool) -> String {
    register_resource(
        pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;

    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    db.insert("widgets", &json!({"name": "Widget One"}))
        .await
        .expect("seed widget row");

    // Explicit cookie key so `signed_session_cookie` signs with the same key
    // the middleware verifies against.
    let state = server::AppState::with_cookie_key(pool.clone(), COOKIE_KEY);
    let app = server::router(state);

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
async fn authenticates_api_key_session_cookie_and_rejects_bad_credentials() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base_url = spawn_server(pool).await;
    let client = reqwest::Client::new();

    let user_id = seed_user(pool).await;

    // 1. Valid bearer API key -> 200.
    let api_key = mint_api_key(pool, user_id).await;
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .expect("api-key request completes");
    assert_eq!(
        response.status(),
        200,
        "a valid bearer API key should resolve to a principal"
    );

    // 2. Valid signed session cookie -> 200.
    let session_token = mint_session(pool, user_id).await;
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Cookie", signed_session_cookie(&session_token))
        .send()
        .await
        .expect("session-cookie request completes");
    assert_eq!(
        response.status(),
        200,
        "a valid signed session cookie should resolve to a principal"
    );

    // 3. The old hardcoded stub token must no longer be accepted.
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", "Bearer 123456")
        .send()
        .await
        .expect("stub-token request completes");
    assert_eq!(
        response.status(),
        401,
        "the hardcoded stub token must be rejected"
    );

    // 4. A well-formed-but-unknown bearer token -> 401.
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", "Bearer sna_not-a-real-key")
        .send()
        .await
        .expect("invalid-key request completes");
    assert_eq!(
        response.status(),
        401,
        "an unknown API key must be rejected"
    );

    // 5. A session cookie signed with the wrong key -> 401 (signature fails,
    // so the cookie is treated as absent).
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header(
            "Cookie",
            format!("{}=tampered-unsigned-value", common::SESSION_COOKIE_NAME),
        )
        .send()
        .await
        .expect("tampered-cookie request completes");
    assert_eq!(
        response.status(),
        401,
        "an unsigned/tampered session cookie must be rejected"
    );

    // 6. No credentials at all -> 401.
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .send()
        .await
        .expect("no-credentials request completes");
    assert_eq!(
        response.status(),
        401,
        "a request with no credentials must be rejected"
    );
}
