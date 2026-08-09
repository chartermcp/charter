//! Tests for the `schema_meta` version marker, which catches a database left
//! behind by Charter's `CREATE TABLE IF NOT EXISTS` migrations, and for
//! `reset_schema`, its recovery path.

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

use db::{Pool, SchemaState};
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
/// helpers — these tests need to observe the pre-`ensure_schema` state.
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
async fn reports_fresh_before_any_schema_is_applied() {
    let harness = empty_db().await;

    let state = db::schema_state(&harness.pool).await.expect("schema state");

    assert_eq!(state, SchemaState::Fresh);
}

#[tokio::test]
async fn ensure_schema_stamps_the_current_version_and_is_idempotent() {
    let harness = empty_db().await;

    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("first ensure_schema");
    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Current
    );

    // The whole point of the marker is that it doesn't make a re-run fail.
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("second ensure_schema");
    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Current
    );
}

#[tokio::test]
async fn refuses_a_database_that_predates_the_marker() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    // Stand in for a database created by a pre-marker Charter: the tables are
    // all there, but nothing recorded a version.
    sqlx::query("DROP TABLE schema_meta")
        .execute(&harness.pool)
        .await
        .expect("drop marker");

    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Stale { found: None }
    );

    let err = db::ensure_schema(&harness.pool, &modules())
        .await
        .expect_err("ensure_schema must refuse a stale database");
    let message = err.to_string();
    assert!(
        message.contains("charter migrate --reset"),
        "error should point at the remedy, got: {message}"
    );
}

#[tokio::test]
async fn refuses_a_database_stamped_by_an_older_version() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    sqlx::query("UPDATE schema_meta SET version = 0 WHERE singleton")
        .execute(&harness.pool)
        .await
        .expect("age the marker");

    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Stale { found: Some(0) }
    );
    assert!(
        db::ensure_schema(&harness.pool, &modules()).await.is_err(),
        "ensure_schema must refuse a database behind SCHEMA_VERSION"
    );
}

#[tokio::test]
async fn refuses_a_database_stamped_by_a_newer_version() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    let ahead = db::SCHEMA_VERSION + 1;
    sqlx::query("UPDATE schema_meta SET version = $1 WHERE singleton")
        .bind(ahead)
        .execute(&harness.pool)
        .await
        .expect("advance the marker");

    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Newer { found: ahead }
    );

    let err = db::ensure_schema(&harness.pool, &modules())
        .await
        .expect_err("ensure_schema must refuse a newer database");
    let message = err.to_string();
    assert!(
        message.contains("Downgrading is not supported"),
        "error should say downgrades aren't supported, got: {message}"
    );
}

#[tokio::test]
async fn a_marker_table_with_no_row_counts_as_stale() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    // An `ensure_schema` killed between creating the marker table and stamping
    // it. Treating this as `Fresh` would let the half-applied schema through.
    sqlx::query("DELETE FROM schema_meta")
        .execute(&harness.pool)
        .await
        .expect("empty the marker");

    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Stale { found: None }
    );
}

#[tokio::test]
async fn reset_schema_recovers_a_stale_database() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    sqlx::query("DROP TABLE schema_meta")
        .execute(&harness.pool)
        .await
        .expect("drop marker");
    assert!(
        db::ensure_schema(&harness.pool, &modules()).await.is_err(),
        "precondition: the database is stale"
    );

    db::reset_schema(&harness.pool, &modules(), &drop_modules())
        .await
        .expect("reset_schema");

    assert_eq!(
        db::schema_state(&harness.pool).await.expect("state"),
        SchemaState::Current
    );
    // And the rebuilt schema is actually usable, not just marked.
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&harness.pool)
        .await
        .expect("query rebuilt users table");
    assert_eq!(users, 0);
}

#[tokio::test]
async fn reset_schema_clears_tables_charter_no_longer_creates() {
    let harness = empty_db().await;
    db::ensure_schema(&harness.pool, &modules())
        .await
        .expect("ensure_schema");

    // Stand in for the dormant Better-Auth tables an older Charter created.
    // A reset has to sweep these, or they linger forever now that no DDL
    // names them. Spelled out as literals because sqlx 0.9 rejects dynamic SQL.
    for sql in [
        "CREATE TABLE verifications (id uuid PRIMARY KEY)",
        "CREATE TABLE oauth_applications (id uuid PRIMARY KEY)",
        "CREATE TABLE invitations (id uuid PRIMARY KEY)",
    ] {
        sqlx::query(sql)
            .execute(&harness.pool)
            .await
            .expect("create legacy table");
    }

    db::reset_schema(&harness.pool, &modules(), &drop_modules())
        .await
        .expect("reset_schema");

    for table in ["verifications", "oauth_applications", "invitations"] {
        let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(format!("public.{table}"))
            .fetch_one(&harness.pool)
            .await
            .expect("check legacy table");
        assert!(!exists, "{table} should have been dropped by reset_schema");
    }
}
