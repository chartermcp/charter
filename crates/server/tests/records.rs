//! Smoke test: boot the real `server` router against a throwaway Postgres
//! testcontainer and drive it over HTTP with `reqwest`. Mirrors the harness in
//! `tests/src/lib.rs` (`TestApp::spawn_full`), scaled down to this crate's own
//! surface (no `api`/auth/queue wiring — just `db` + `server`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::Arc;
use std::time::Duration;

use db::{CreateResource, Database, Manager, Resources};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;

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

    // 3. Create the resource's data table via `db::Manager::ensure_table`
    // (the same DDL path `charter import`/admin resource-creation uses),
    // rather than hand-rolling `CREATE TABLE` — this keeps the test honest
    // about the real table shape (`id`/`created_at`/`updated_at`/`deleted_at`/`data`).
    let manager = Manager::new(pool.clone());
    manager
        .ensure_table("widgets")
        .await
        .expect("create widgets table");

    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));

    // Register "widgets" in the `resources` registry so `resource_middleware`
    // lets requests through — it looks the resource up by name and requires
    // `enabled`.
    Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: "widgets".to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("register widgets resource");

    // Seed one row so `GET /widgets` has something to return.
    let inserted = db
        .insert("widgets", &json!({"name": "Widget One"}))
        .await
        .expect("insert widget row");

    // 4. Build the real router against the real `Postgres` backend.
    let state = server::AppState::new(Arc::new(db::Postgres::new(pool.clone())));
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

    // 5a. GET /widgets with the stub bearer token -> 200, JSON:API doc
    // containing the inserted record.
    let response = client
        .get(format!("{base_url}/widgets"))
        .header("Authorization", "Bearer 123456")
        .send()
        .await
        .expect("GET /widgets request completes");
    assert_eq!(response.status(), 200, "GET /widgets should succeed");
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
        .get(format!("{base_url}/widgets/{missing_id}"))
        .header("Authorization", "Bearer 123456")
        .send()
        .await
        .expect("GET /widgets/{id} request completes");
    assert_eq!(
        response.status(),
        404,
        "a random id should not match any row"
    );

    // 5c. GET /widgets with no Authorization header -> 401.
    let response = client
        .get(format!("{base_url}/widgets"))
        .send()
        .await
        .expect("unauthenticated GET /widgets request completes");
    assert_eq!(
        response.status(),
        401,
        "missing bearer token should be rejected by auth_middleware"
    );
}
