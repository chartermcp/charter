//! Tests for `ensure_schema` / `reset_schema`: what a fresh apply creates, that
//! re-applying is harmless, and what a reset does and does not delete.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::time::Duration;

use db::Pool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

/// A container with **no** schema applied, unlike the other suites' `fresh_db`
/// helpers — these tests drive `ensure_schema` themselves.
async fn empty_db() -> DbHarness {
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres");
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
        .expect("connect pg");
    DbHarness {
        pool,
        _container: container,
    }
}

fn modules() -> Vec<&'static [&'static str]> {
    vec![ledger::STATEMENTS]
}

fn drop_modules() -> Vec<&'static [&'static str]> {
    vec![ledger::DROP_STATEMENTS]
}

#[tokio::test]
async fn ensure_schema_creates_a_usable_schema_and_is_idempotent() {
    let harness = empty_db().await;

    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("first ensure_schema");

    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_users")
        .fetch_one(&harness.pool)
        .await
        .expect("query the users table");
    assert_eq!(users, 0);

    // Every statement is `IF NOT EXISTS`, so a re-run must be a no-op rather
    // than an error.
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("second ensure_schema");
}

#[tokio::test]
async fn reset_schema_rebuilds_the_schema_and_drops_its_data() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    sqlx::query("INSERT INTO metadata_users (name, email) VALUES ('Ada', 'ada@example.com')")
        .execute(&harness.pool)
        .await
        .expect("seed a row");

    db::reset_schema(&harness.pool, &modules(), &drop_modules())
        .await
        .expect("reset_schema");

    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_users")
        .fetch_one(&harness.pool)
        .await
        .expect("query the rebuilt users table");
    assert_eq!(users, 0, "reset rebuilds the table empty");
}

#[tokio::test]
async fn reset_schema_clears_tables_charter_no_longer_creates() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    // Stand in for the dormant Better-Auth tables an older Charter created,
    // plus the separate admin and service-account tables it created before
    // operators became users. A reset has to sweep these, or they linger
    // forever now that no DDL names them. Spelled out as literals because
    // sqlx 0.9 rejects dynamic SQL.
    for sql in [
        "CREATE TABLE verifications (id uuid PRIMARY KEY)",
        "CREATE TABLE oauth_applications (id uuid PRIMARY KEY)",
        "CREATE TABLE invitations (id uuid PRIMARY KEY)",
        "CREATE TABLE metadata_admins (id uuid PRIMARY KEY)",
        "CREATE TABLE metadata_admin_identities (
            id        uuid PRIMARY KEY,
            admin_id  uuid NOT NULL REFERENCES metadata_admins(id)
        )",
        "CREATE TABLE metadata_service_accounts (id uuid PRIMARY KEY)",
    ] {
        sqlx::query(sql)
            .execute(&harness.pool)
            .await
            .expect("create legacy table");
    }

    db::reset_schema(&harness.pool, &modules(), &drop_modules())
        .await
        .expect("reset_schema");

    for table in [
        "verifications",
        "oauth_applications",
        "invitations",
        "metadata_admin_identities",
        "metadata_service_accounts",
        "metadata_admins",
    ] {
        assert!(
            !table_exists(&harness.pool, table).await,
            "{table} should have been dropped by reset_schema"
        );
    }
}

/// A reset drops what Charter created, and nothing else. Resource data tables
/// are named verbatim now, so `users` is a legal resource name sitting next to
/// `metadata_users` — `examples/homes.yaml` defines exactly that.
#[tokio::test]
async fn reset_schema_keeps_resource_data_tables() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    let manager = db::Manager::new(harness.pool.clone());
    manager.ensure_table("users").await.expect("ensure_table");
    sqlx::query(r#"INSERT INTO "users" (data) VALUES ('{"name":"ada"}'::jsonb)"#)
        .execute(&harness.pool)
        .await
        .expect("seed the resource table");

    db::reset_schema(&harness.pool, &modules(), &drop_modules())
        .await
        .expect("reset_schema");

    let rows: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "users""#)
        .fetch_one(&harness.pool)
        .await
        .expect("the resource table survives a reset");
    assert_eq!(rows, 1, "reset must not touch user resource tables");
}

async fn table_exists(pool: &Pool, name: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(format!("public.{name}"))
        .fetch_one(pool)
        .await
        .expect("check table")
}
