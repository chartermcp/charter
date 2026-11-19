//! `/setup` creates the first operator from `CHARTER_SETUP_TOKEN` and then
//! refuses that secret.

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

use std::net::SocketAddr;

use axum::Router;
use kernel::db::testing::PrivateDatabase;
use sqlx::PgPool;
use tokio::net::TcpListener;

const LOCAL_PROFILE: server::RuntimeProfile = server::RuntimeProfile {
    app_env: server::AppEnv::Test,
    loopback_bind: true,
};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const OTHER_TOKEN: &str = "fedcba9876543210fedcba9876543210";

struct Running {
    _db: PrivateDatabase,
    pool: PgPool,
    base: String,
}

async fn start(secret: Option<&str>) -> Running {
    let url = common::shared_database_url().await;
    let db = kernel::db::testing::connect_private(url, 4)
        .await
        .expect("private database");
    let pool = db.pool().clone();
    let state = server::AppState::new(kernel::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("app state");
    let mut app = server::router(state.clone());
    if let Some(secret) = secret {
        app = app.merge(server::setup_router(
            state,
            server::tokens::hash_api_key(secret),
        ));
    }
    let base = spawn(app).await;
    Running {
        _db: db,
        pool,
        base,
    }
}

async fn spawn(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });
    format!("http://{address}")
}

fn form_body(token: &str, name: &str, email: &str) -> String {
    format!(
        "token={}&name={}&email={}",
        encode(token),
        encode(name),
        encode(email)
    )
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[(byte >> 4) as usize]));
                out.push(char::from(HEX[(byte & 0x0f) as usize]));
            }
        }
    }
    out
}

async fn post(base: &str, token: &str, name: &str, email: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}/setup"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form_body(token, name, email))
        .send()
        .await
        .expect("POST /setup")
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .expect("count")
}

#[tokio::test]
async fn setup_is_404_when_no_token_is_configured() {
    let running = start(None).await;
    let response = reqwest::get(format!("{}/setup", running.base))
        .await
        .expect("GET /setup");
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn a_wrong_secret_does_not_create_an_operator_or_burn_the_token() {
    let running = start(Some(TOKEN)).await;
    let page = reqwest::get(format!("{}/setup", running.base))
        .await
        .expect("GET /setup");
    assert_eq!(page.status(), 200);
    let html = page.text().await.expect("body");
    assert!(html.contains("Setup secret"));

    let rejected = post(
        &running.base,
        "not-the-setup-secret-not-the-one",
        "Ada",
        "ada@example.com",
    )
    .await;
    assert_eq!(rejected.status(), 400);
    let body = rejected.text().await.expect("body");
    assert!(body.contains("not accepted"));
    assert_eq!(
        count(&running.pool, "SELECT count(*) FROM metadata_users").await,
        0
    );
    let consumed: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT consumed_at FROM metadata_setup_nonce")
            .fetch_one(&running.pool)
            .await
            .expect("nonce");
    assert!(consumed.is_none());
    let failures: i32 = sqlx::query_scalar(
        "SELECT count FROM metadata_token_throttles WHERE scope = 'setup_token' AND ip = '127.0.0.1'",
    )
    .fetch_one(&running.pool)
    .await
    .expect("throttle");
    assert_eq!(failures, 1);
}

#[tokio::test]
async fn a_correct_submit_creates_one_operator_and_then_closes() {
    let running = start(Some(TOKEN)).await;
    let created = post(&running.base, TOKEN, "Ada Lovelace", "Ada@Example.com").await;
    assert_eq!(created.status(), 200);
    let body = created.text().await.expect("body");
    let key = body
        .split_once(r#"id="api-key">"#)
        .and_then(|(_, rest)| rest.split_once("</code>"))
        .map(|(key, _)| key)
        .expect("api key in the page");
    assert!(key.starts_with("crt_"));
    assert!(!body.contains(TOKEN));

    let admins: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_users WHERE admin_since IS NOT NULL AND email = 'ada@example.com'",
    )
    .fetch_one(&running.pool)
    .await
    .expect("admins");
    assert_eq!(admins, 1);
    let accounts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_accounts a JOIN metadata_users u ON u.id = a.user_id WHERE u.email = 'ada@example.com'",
    )
    .fetch_one(&running.pool)
    .await
    .expect("accounts");
    assert_eq!(accounts, 0);
    let keys: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_api_keys k JOIN metadata_users u ON u.id = k.user_id WHERE u.email = 'ada@example.com' AND k.name = 'Setup key' AND k.token_hash = $1",
    )
    .bind(server::tokens::hash_api_key(key))
    .fetch_one(&running.pool)
    .await
    .expect("keys");
    assert_eq!(keys, 1);
    let ledger: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_ledger WHERE subject->>'type' = 'setup' AND action IN ('user.created', 'admin.granted', 'api_key.created')",
    )
    .fetch_one(&running.pool)
    .await
    .expect("ledger");
    assert_eq!(ledger, 3);

    let again = reqwest::get(format!("{}/setup", running.base))
        .await
        .expect("GET /setup");
    assert_eq!(again.status(), 404);
    let posted = post(&running.base, TOKEN, "Ada Lovelace", "ada@example.com").await;
    assert_eq!(posted.status(), 404);
    assert_eq!(
        count(&running.pool, "SELECT count(*) FROM metadata_users").await,
        1
    );
}

#[tokio::test]
async fn five_wrong_secrets_lock_the_correct_one_out() {
    let running = start(Some(TOKEN)).await;
    for _ in 0..5 {
        let response = post(
            &running.base,
            "wrong-setup-secret-wrong-setup-secret",
            "Ada",
            "ada@example.com",
        )
        .await;
        assert_eq!(response.status(), 400);
    }
    let locked = post(&running.base, TOKEN, "Ada", "ada@example.com").await;
    assert_eq!(locked.status(), 429);
    let body = locked.text().await.expect("body");
    assert!(body.contains("Too many attempts"));
    assert_eq!(
        count(&running.pool, "SELECT count(*) FROM metadata_users").await,
        0
    );
    let consumed: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT consumed_at FROM metadata_setup_nonce")
            .fetch_one(&running.pool)
            .await
            .expect("nonce");
    assert!(consumed.is_none());
}

#[tokio::test]
async fn an_existing_operator_leaves_setup_closed() {
    let running = start(Some(TOKEN)).await;
    sqlx::query(
        "INSERT INTO metadata_users (name, email, email_verified, role, admin_since)
         VALUES ('Existing', 'existing@example.com', true, 'admin', now())",
    )
    .execute(&running.pool)
    .await
    .expect("seed operator");

    let page = reqwest::get(format!("{}/setup", running.base))
        .await
        .expect("GET /setup");
    assert_eq!(page.status(), 404);
    let posted = post(&running.base, TOKEN, "Ada", "ada@example.com").await;
    assert_eq!(posted.status(), 404);
    assert_eq!(
        count(&running.pool, "SELECT count(*) FROM metadata_users").await,
        1
    );
}

#[tokio::test]
async fn a_bad_email_and_a_duplicate_email_do_not_burn_the_token() {
    let running = start(Some(TOKEN)).await;
    sqlx::query(
        "INSERT INTO metadata_users (name, email, email_verified, role)
         VALUES ('Taken', 'taken@example.com', true, 'user')",
    )
    .execute(&running.pool)
    .await
    .expect("seed user");

    let invalid = post(&running.base, TOKEN, "Ada", "not-an-email").await;
    assert_eq!(invalid.status(), 400);
    assert!(invalid.text().await.expect("body").contains("valid email"));

    let duplicate = post(&running.base, TOKEN, "Ada", "taken@example.com").await;
    assert_eq!(duplicate.status(), 400);
    assert!(
        duplicate
            .text()
            .await
            .expect("body")
            .contains("already in use")
    );
    let consumed: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT consumed_at FROM metadata_setup_nonce")
            .fetch_one(&running.pool)
            .await
            .expect("nonce");
    assert!(consumed.is_none());

    let created = post(&running.base, TOKEN, "Ada", "ada@example.com").await;
    assert_eq!(created.status(), 200);
}

#[tokio::test]
async fn replacing_the_secret_before_submit_adopts_it_and_after_submit_does_not() {
    let url = common::shared_database_url().await.to_owned();
    let db = kernel::db::testing::connect_private(&url, 4)
        .await
        .expect("private database");
    let pool = db.pool().clone();
    let base = spawn_with(&pool, TOKEN).await;

    let page = reqwest::get(format!("{base}/setup"))
        .await
        .expect("GET /setup");
    assert_eq!(page.status(), 200);

    let base = spawn_with(&pool, OTHER_TOKEN).await;
    let rejected = post(&base, TOKEN, "Ada", "ada@example.com").await;
    assert_eq!(rejected.status(), 400);
    let created = post(&base, OTHER_TOKEN, "Ada", "ada@example.com").await;
    assert_eq!(created.status(), 200);

    let base = spawn_with(&pool, TOKEN).await;
    let closed = reqwest::get(format!("{base}/setup"))
        .await
        .expect("GET /setup");
    assert_eq!(closed.status(), 404);
    drop(db);
}

async fn spawn_with(pool: &PgPool, secret: &str) -> String {
    let state = server::AppState::new(kernel::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("app state");
    let app = server::router(state.clone()).merge(server::setup_router(
        state,
        server::tokens::hash_api_key(secret),
    ));
    spawn(app).await
}

#[tokio::test]
async fn two_overlapping_submits_create_one_operator() {
    let running = start(Some(TOKEN)).await;
    let client = reqwest::Client::new();
    let body = form_body(TOKEN, "Ada", "ada@example.com");
    let first = client
        .post(format!("{}/setup", running.base))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body.clone());
    let second = client
        .post(format!("{}/setup", running.base))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body);
    let (left, right) = tokio::join!(first.send(), second.send());
    let left = left.expect("first submit");
    let right = right.expect("second submit");
    let mut statuses = [left.status().as_u16(), right.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(
        statuses,
        [200, 404],
        "one submit wins and the other is closed"
    );
    assert_eq!(
        count(
            &running.pool,
            "SELECT count(*) FROM metadata_users WHERE admin_since IS NOT NULL"
        )
        .await,
        1
    );
    assert_eq!(
        count(&running.pool, "SELECT count(*) FROM metadata_api_keys").await,
        1
    );
}

#[tokio::test]
async fn get_setup_does_not_wait_on_the_nonce_lock() {
    let running = start(Some(TOKEN)).await;
    sqlx::query("INSERT INTO metadata_setup_nonce (id, token_hash) VALUES (true, 'stale')")
        .execute(&running.pool)
        .await
        .expect("nonce");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .expect("client");

    let mut held = running.pool.begin().await.expect("begin");
    sqlx::query("SELECT id FROM metadata_setup_nonce WHERE id = true FOR UPDATE")
        .execute(&mut *held)
        .await
        .expect("lock nonce");
    let open = client
        .get(format!("{}/setup", running.base))
        .send()
        .await
        .expect("GET while the nonce row is locked");
    assert_eq!(open.status(), 200);
    held.rollback().await.expect("unlock");

    let hash: String = sqlx::query_scalar("SELECT token_hash FROM metadata_setup_nonce")
        .fetch_one(&running.pool)
        .await
        .expect("hash");
    assert_eq!(hash, "stale");

    sqlx::query("UPDATE metadata_setup_nonce SET consumed_at = now() WHERE id = true")
        .execute(&running.pool)
        .await
        .expect("consume");
    let mut held = running.pool.begin().await.expect("begin");
    sqlx::query("SELECT id FROM metadata_setup_nonce WHERE id = true FOR UPDATE")
        .execute(&mut *held)
        .await
        .expect("lock nonce");
    let closed = client
        .get(format!("{}/setup", running.base))
        .send()
        .await
        .expect("GET after the secret is used");
    assert_eq!(closed.status(), 404);
    held.rollback().await.expect("unlock");
}
