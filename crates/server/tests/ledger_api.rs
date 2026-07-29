//! Integration tests for `server`'s read-only ledger HTTP API mounted at
//! `/v1/metadata/ledger` (admin-guarded, paginated, filterable) and the ungated
//! liveness/readiness probes (`/healthz`, `/readyz`).
//!
//! Mirrors `tests/tests/ledger_api.rs` (which asserts the same for `api`):
//! records are seeded in-process via `Ledger::append` (there are no write
//! endpoints), then read back over HTTP as an authenticated admin. `/healthz`
//! answers 200 without any credentials and before any user exists.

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

use ledger::{AppendRecord, Entity, Ledger, PostgresLedger};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use uuid::Uuid;

use common::{COOKIE_KEY, mint_api_key, seed_user, set_role, start_db};

const LEDGER_PATH: &str = "/v1/metadata/ledger";

/// Boot the server core router (health probes + gated ledger plane), signed with
/// the test cookie key, and return its base URL.
async fn spawn_server(pool: &sqlx::PgPool) -> String {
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

fn user(kind: &str, id: &str) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_owned(),
        label: None,
    }
}

/// Mint an admin API key so requests to the admin-gated ledger plane succeed.
async fn admin_key(pool: &sqlx::PgPool) -> String {
    let user_id = seed_user(pool).await;
    set_role(pool, user_id, "admin").await;
    mint_api_key(pool, user_id).await
}

/// Seed three audit records (two `order.paid`, one `subscription.created`) and
/// return the id of the `subscription.created` record.
async fn seed_records(pool: &sqlx::PgPool) -> Uuid {
    let ledger = PostgresLedger::new(pool.clone());
    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "1")),
            data: Some(json!({ "amount": 100 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #1");
    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "2")),
            data: Some(json!({ "amount": 200 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #2");
    ledger
        .append(AppendRecord {
            action: "subscription.created".to_owned(),
            subject: Some(user("user", "1")),
            ..Default::default()
        })
        .await
        .expect("seed subscription.created")
        .id
}

async fn get_admin(base: &str, key: &str, path: &str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .get(format!("{base}{path}"))
        .bearer_auth(key)
        .send()
        .await
        .expect("request completes");
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

#[tokio::test]
async fn healthz_is_ungated_200() {
    // Uninstalled DB: the data/auth/metadata planes are all closed, but the
    // liveness probe must still answer 200 without credentials.
    let test_db = common::start_db_uninstalled().await;
    let base = spawn_server(&test_db.pool).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}/healthz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ok");
}

#[tokio::test]
async fn readyz_reports_ready_when_db_reachable() {
    let test_db = start_db().await;
    let base = spawn_server(&test_db.pool).await;

    let resp = reqwest::Client::new()
        .get(format!("{base}/readyz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ready");
}

#[tokio::test]
async fn index_lists_all_records_with_pagination_meta() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;
    seed_records(pool).await;
    let key = admin_key(pool).await;

    let (status, body) = get_admin(&base, &key, LEDGER_PATH).await;
    assert_eq!(status, 200, "admin index should be 200: {body:?}");
    assert_eq!(body["data"].as_array().expect("data array").len(), 3);
    assert_eq!(body["meta"]["total"], 3);
    assert_eq!(body["meta"]["limit"], 100);
    assert_eq!(body["meta"]["offset"], 0);
    assert_eq!(body["meta"]["pages"], 1);
    assert_eq!(body["data"][0]["type"], "ledger");
}

#[tokio::test]
async fn index_filters_by_action_and_subject() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;
    seed_records(pool).await;
    let key = admin_key(pool).await;

    let (_s, by_action) = get_admin(&base, &key, &format!("{LEDGER_PATH}?action=order.paid")).await;
    assert_eq!(by_action["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_action["meta"]["total"], 2);

    // subject `user/1` appears on one order.paid and the subscription.created.
    let (_s, by_subject) = get_admin(
        &base,
        &key,
        &format!("{LEDGER_PATH}?subject_type=user&subject_id=1"),
    )
    .await;
    assert_eq!(by_subject["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_subject["meta"]["total"], 2);

    // action + subject together narrows to the single matching record.
    let (_s, both) = get_admin(
        &base,
        &key,
        &format!("{LEDGER_PATH}?action=order.paid&subject_id=1"),
    )
    .await;
    assert_eq!(both["data"].as_array().expect("data").len(), 1);
}

#[tokio::test]
async fn index_paginates_with_limit_and_offset() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;
    seed_records(pool).await;
    let key = admin_key(pool).await;

    let (status, page) = get_admin(&base, &key, &format!("{LEDGER_PATH}?_limit=1&_offset=0")).await;
    assert_eq!(status, 200);
    assert_eq!(page["data"].as_array().expect("data").len(), 1);
    assert_eq!(page["meta"]["limit"], 1);
    assert_eq!(page["meta"]["total"], 3, "total ignores the page limit");
    assert_eq!(page["meta"]["pages"], 3);
    assert_eq!(page["meta"]["currentPage"], 1);
}

#[tokio::test]
async fn show_returns_a_record_or_404() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;
    let sub = seed_records(pool).await;
    let key = admin_key(pool).await;

    let (status, body) = get_admin(&base, &key, &format!("{LEDGER_PATH}/{sub}")).await;
    assert_eq!(status, 200, "show should be 200: {body:?}");
    assert_eq!(body["data"]["id"], sub.to_string());
    assert_eq!(body["data"]["attributes"]["action"], "subscription.created");

    let (missing, _body) =
        get_admin(&base, &key, &format!("{LEDGER_PATH}/{}", Uuid::new_v4())).await;
    assert_eq!(missing, 404, "unknown id should be 404");
}

#[tokio::test]
async fn index_requires_admin() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base = spawn_server(pool).await;

    // A plain (non-admin) member is forbidden.
    let user_id = seed_user(pool).await;
    let key = mint_api_key(pool, user_id).await;
    let (status, body) = get_admin(&base, &key, LEDGER_PATH).await;
    assert_eq!(status, 403, "non-admin must be forbidden: {body:?}");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("forbidden"));
}
