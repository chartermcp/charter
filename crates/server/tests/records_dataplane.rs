//! End-to-end coverage for the ported data-plane write side (US-004): CRUD with
//! query params (`_sort`/`_limit`/`_offset`/`fields`/`field__op`), `?include=`
//! sideloading, and CSV import preview + dispatch drained by a real
//! `queue::Worker`. Boots the `server` router against a throwaway Postgres
//! testcontainer and drives it over HTTP with `reqwest`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::too_many_lines,
    clippy::str_to_string
)]

mod common;

use std::time::{Duration, Instant};

use db::Batches;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use uuid::Uuid;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};

/// Boot the real `server` router against `pool` and return its base URL.
async fn spawn_server(pool: &sqlx::PgPool) -> String {
    let state = server::AppState::new(pool.clone());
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

// ---------------------------------------------------------------------------
// CRUD + query params
// ---------------------------------------------------------------------------

#[tokio::test]
async fn crud_with_sort_filter_fields_and_pagination() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "products",
        false,
        &[
            FieldSpec::new("name", "string").sortable().searchable(),
            FieldSpec::new("price", "number").sortable(),
        ],
        &[
            PermSpec::new("user", "read", &["name", "price"]),
            PermSpec::new("user", "create", &["name", "price"]),
            PermSpec::new("user", "update", &["name", "price"]),
            PermSpec::new("user", "delete", &["name", "price"]),
        ],
    )
    .await;

    let base = spawn_server(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let client = reqwest::Client::new();

    // Create three products via POST (JSON:API envelope).
    let create = |name: &str, price: f64| {
        let bearer = bearer.clone();
        let client = client.clone();
        let base = base.clone();
        let body = json!({ "data": { "type": "products", "attributes": { "name": name, "price": price } } });
        async move {
            let r = client
                .post(format!("{base}/v1/products"))
                .header("Authorization", &bearer)
                .json(&body)
                .send()
                .await
                .expect("create request");
            assert_eq!(r.status(), 201, "create should return 201");
            let v: Value = r.json().await.expect("create json");
            Uuid::parse_str(v["data"]["id"].as_str().expect("id")).expect("uuid")
        }
    };
    let alpha = create("Alpha", 30.0).await;
    let _beta = create("Beta", 10.0).await;
    let _gamma = create("Gamma", 20.0).await;

    // _sort ascending by price -> Beta(10), Gamma(20), Alpha(30).
    let v: Value = client
        .get(format!("{base}/v1/products?_sort=price"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let data = v["data"].as_array().unwrap();
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["attributes"]["price"], json!(10.0));
    assert_eq!(data[2]["attributes"]["price"], json!(30.0));
    assert_eq!(v["meta"]["total"], json!(3));

    // Filter price__gte=20 sorted desc -> Alpha(30), Gamma(20).
    let v: Value = client
        .get(format!("{base}/v1/products?price__gte=20&_sort=-price"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let data = v["data"].as_array().unwrap();
    assert_eq!(data.len(), 2, "two products priced >= 20");
    assert_eq!(data[0]["attributes"]["name"], "Alpha");
    assert_eq!(data[1]["attributes"]["name"], "Gamma");

    // Sparse fieldset: `fields=name` drops `price` from attributes.
    let v: Value = client
        .get(format!("{base}/v1/products?fields=name"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let attrs = &v["data"][0]["attributes"];
    assert!(attrs.get("name").is_some(), "name present");
    assert!(attrs.get("price").is_none(), "price projected out");

    // Pagination: _limit=1 -> one row, but total still reports all matches.
    let v: Value = client
        .get(format!("{base}/v1/products?_limit=1&_offset=1&_sort=price"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 1);
    assert_eq!(v["meta"]["total"], json!(3));
    assert_eq!(v["meta"]["limit"], json!(1));
    assert_eq!(v["data"][0]["attributes"]["name"], "Gamma");

    // Show single.
    let r = client
        .get(format!("{base}/v1/products/{alpha}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"]["attributes"]["name"], "Alpha");

    // PATCH merges: price changes, name preserved.
    let r = client
        .patch(format!("{base}/v1/products/{alpha}"))
        .header("Authorization", &bearer)
        .json(&json!({ "data": { "type": "products", "attributes": { "price": 99.0 } } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"]["attributes"]["price"], json!(99.0));
    assert_eq!(v["data"]["attributes"]["name"], "Alpha");

    // PUT replaces wholesale.
    let r = client
        .put(format!("{base}/v1/products/{alpha}"))
        .header("Authorization", &bearer)
        .json(&json!({ "data": { "type": "products", "attributes": { "name": "Alpha2", "price": 5.0 } } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"]["attributes"]["name"], "Alpha2");

    // Validation failure: a non-numeric price is 422.
    let r = client
        .post(format!("{base}/v1/products"))
        .header("Authorization", &bearer)
        .json(&json!({ "data": { "type": "products", "attributes": { "name": "Bad", "price": "not-a-number" } } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422, "invalid attribute type should be 422");

    // Type mismatch: data.type disagrees with the path -> 409.
    let r = client
        .post(format!("{base}/v1/products"))
        .header("Authorization", &bearer)
        .json(
            &json!({ "data": { "type": "widgets", "attributes": { "name": "X", "price": 1.0 } } }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409, "data.type mismatch should be 409");

    // DELETE -> 204, then GET -> 404.
    let r = client
        .delete(format!("{base}/v1/products/{alpha}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let r = client
        .get(format!("{base}/v1/products/{alpha}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404, "deleted row should 404");
}

// ---------------------------------------------------------------------------
// ?include= sideloading
// ---------------------------------------------------------------------------

#[tokio::test]
async fn include_sideloads_many_to_one_relation() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "authors",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;
    register_resource(
        pool,
        "posts",
        false,
        &[
            FieldSpec::new("title", "string"),
            FieldSpec::new("author", "string").relation("authors"),
        ],
        &[
            PermSpec::new("user", "read", &["title", "author"]),
            PermSpec::new("user", "create", &["title", "author"]),
        ],
    )
    .await;

    let base = spawn_server(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let client = reqwest::Client::new();

    // Seed an author row directly (no create permission needed for the read
    // side under test).
    let db = test_db_database(pool);
    let author = db
        .insert("authors", &json!({ "name": "Ann Author" }))
        .await
        .expect("insert author");

    // Create a post referencing the author via the write endpoint.
    let r = client
        .post(format!("{base}/v1/posts"))
        .header("Authorization", &bearer)
        .json(&json!({ "data": { "type": "posts", "attributes": {
            "title": "Hello", "author": author.id.to_string()
        } } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201, "create post");

    // GET with ?include=author sideloads the author.
    let v: Value = client
        .get(format!("{base}/v1/posts?include=author"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let linkage = &v["data"][0]["relationships"]["author"]["data"];
    assert_eq!(linkage["type"], "authors");
    assert_eq!(linkage["id"], author.id.to_string());

    let included = v["included"].as_array().expect("included present");
    assert_eq!(included.len(), 1, "one sideloaded author");
    assert_eq!(included[0]["type"], "authors");
    assert_eq!(included[0]["id"], author.id.to_string());
    assert_eq!(included[0]["attributes"]["name"], "Ann Author");

    // An include the role cannot read is a 400 INVALID_INCLUDE.
    let r = client
        .get(format!("{base}/v1/posts?include=ghost"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400, "unknown include -> 400");
}

// ---------------------------------------------------------------------------
// CSV import preview + dispatch drained by a real worker
// ---------------------------------------------------------------------------

#[tokio::test]
async fn csv_import_preview_and_dispatch() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "items",
        false,
        &[
            FieldSpec::new("name", "string").required(),
            FieldSpec::new("qty", "number"),
        ],
        &[
            PermSpec::new("user", "read", &["name", "qty"]),
            PermSpec::new("user", "import", &["name", "qty"]),
        ],
    )
    .await;

    let base = spawn_server(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let client = reqwest::Client::new();

    let csv = "name,qty\nWidget,5\nGadget,7\nGizmo,9\n";

    // Preview is synchronous and returns the column mapping + row count.
    let r = client
        .post(format!("{base}/v1/items/import?action=preview"))
        .header("Authorization", &bearer)
        .body(csv)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "preview -> 200");
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"]["type"], "csv_import_preview");
    assert_eq!(v["data"]["attributes"]["total_rows"], json!(3));

    // Import stages the rows and dispatches a batch (202 Accepted).
    let r = client
        .post(format!("{base}/v1/items/import?action=import"))
        .header("Authorization", &bearer)
        .body(csv)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202, "import -> 202");
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"]["type"], "csv_import");
    assert_eq!(v["data"]["attributes"]["total_rows"], json!(3));
    let batch_id = Uuid::parse_str(
        v["data"]["attributes"]["batch_id"]
            .as_str()
            .expect("batch_id"),
    )
    .unwrap();

    // Rows are staged pending before the worker runs.
    let (staged,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_import_rows")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(staged, 3, "three rows staged");

    // Drain the batch with the same worker the binary runs — going through the
    // shared allow-list keeps this test honest about the queues and job types a
    // real `charter work` process would consume.
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = pool.clone();
    let handle = tokio::spawn(async move {
        server::jobs::worker(worker_pool, otel::noop())
            .concurrency(2)
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_for_batch_finish(pool, batch_id, Duration::from_secs(30)).await;

    let (inserted,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM csv_import_rows WHERE status = 'inserted'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(inserted, 3, "every staged row inserted");

    // Data landed in the items table (mounted as `_items`).
    let (items,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM _items")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(items, 3, "every imported row landed in the items table");

    tx.send(()).unwrap();
    handle.await.unwrap();
}

fn test_db_database(pool: &sqlx::PgPool) -> std::sync::Arc<dyn db::Database> {
    std::sync::Arc::new(db::Postgres::new(pool.clone()))
}

async fn wait_for_batch_finish(pool: &sqlx::PgPool, batch_id: Uuid, timeout: Duration) {
    let batches = Batches::new(pool.clone());
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(row) = batches.find(batch_id).await.expect("find batch") {
            if row.finished_at.is_some() {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "batch {batch_id} did not finish within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
