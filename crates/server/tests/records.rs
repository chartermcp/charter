//! Smoke test: boot the real `server` router against a throwaway Postgres
//! testcontainer and drive it over HTTP with `reqwest`. Mirrors the harness in
//! `tests/src/lib.rs` (`TestApp::spawn_full`), scaled down to this crate's own
//! surface (`db` + `server`, plus a real bearer API key minted through
//! `db::auth`).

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
use std::time::Duration;

use db::Database;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;

use common::{FieldSpec, PermSpec, mark_installed, mint_api_key, register_resource, seed_user};

#[tokio::test]
async fn get_index_show_and_unauthenticated_access() {
    // Surfaces the `tracing::error!` the server's `ApiError::From` impls emit on
    // a database failure, which otherwise vanish silently in a test binary.
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    // 1. Throwaway Postgres container, matching the tag used by the repo's
    // shared `tests` harness.
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres container");

    let host = container.get_host().await.expect("container host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect to test postgres");

    // 2. Standard schema (registry tables `resources`/`permissions`/`fields`,
    // auth, queue, setup) plus the `ledger` module's tables — same call the
    // shared harness makes.
    db::ensure_schema(&pool, &[ledger::STATEMENTS])
        .await
        .expect("apply schema");

    // Stamp the `setup` table as installed so the `require_setup` gate on the
    // data plane opens (this test builds its container inline rather than via
    // the shared `start_db` helper).
    mark_installed(&pool).await;

    // 3. Register "widgets" in the registry with its data table, a `name`
    // string field, and a `read` permission for the `user` role exposing
    // `name`. The data plane needs a matched `(role, action)` permission and a
    // projected field set, so a bare enabled resource is no longer enough.
    register_resource(
        &pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;

    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));

    // Seed one row so `GET /widgets` has something to return.
    let inserted = db
        .insert("widgets", &json!({"name": "Widget One"}))
        .await
        .expect("insert widget row");

    // Mint a real bearer API key (the hardcoded stub token is gone): create a
    // user and an `api_keys` row, and keep the plaintext token to authenticate.
    let user_id = seed_user(&pool).await;
    let api_key = mint_api_key(&pool, user_id).await;
    let bearer = format!("Bearer {api_key}");

    // 4. Build the real router against the real `Postgres` backend.
    let state = server::AppState::new(pool.clone());
    let app = server::router(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    let base_url = format!("http://{address}");

    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });

    let client = reqwest::Client::new();

    // 5a. GET /widgets with a valid bearer API key -> 200, JSON:API doc
    // containing the inserted record.
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets request completes");
    assert_eq!(response.status(), 200, "GET /v1/widgets should succeed");
    let body: Value = response.json().await.expect("GET /widgets json body");
    let data = body["data"].as_array().expect("data is an array");
    assert_eq!(data.len(), 1, "expected exactly the seeded widget row");
    assert_eq!(
        data[0]["type"], "widgets",
        "resource type is the raw, client-facing resource name"
    );
    assert_eq!(data[0]["id"], inserted.id.to_string());
    assert_eq!(data[0]["attributes"]["name"], "Widget One");

    // 5b. GET /widgets/{random-uuid} with the token -> 404 (no such row).
    let missing_id = uuid::Uuid::new_v4();
    let response = client
        .get(format!("{base_url}/v1/widgets/{missing_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} request completes");
    assert_eq!(
        response.status(),
        404,
        "a random id should not match any row"
    );

    // 5c. GET /widgets with no Authorization header -> 401.
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .send()
        .await
        .expect("unauthenticated GET /v1/widgets request completes");
    assert_eq!(
        response.status(),
        401,
        "missing bearer token should be rejected by auth_middleware"
    );
}
