//! Tests for `migrate` / `reset_schema` / `migration_status`: what a fresh
//! apply creates, that re-applying and adopting a pre-migrations database are
//! harmless, what a reset does and does not delete, and how the schema's
//! state is reported.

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

use kernel::db::Pool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

const fn pg(pool: &Pool) -> &sqlx::PgPool {
    pool.as_postgres().expect("postgres harness")
}

/// A container with **no** schema applied, unlike the other suites' `fresh_db`
/// helpers — these tests drive `migrate` themselves.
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
    let pg = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect pg");
    DbHarness {
        pool: Pool::Postgres(pg),
        _container: container,
    }
}

/// Number of migrations embedded in the binary, as an `i64` for comparing
/// against `count(*)` query results.
fn migration_count() -> i64 {
    i64::try_from(kernel::db::MIGRATOR.iter().count()).expect("migration count fits in i64")
}

#[tokio::test]
async fn migrate_creates_a_usable_schema_and_is_idempotent() {
    let harness = empty_db().await;

    kernel::db::migrate(&harness.pool)
        .await
        .expect("first migrate");

    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_users")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query the users table");
    assert_eq!(users, 0);

    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_migrations")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query metadata_migrations");
    assert_eq!(applied, migration_count());

    // sqlx skips versions already recorded in `metadata_migrations`, so a
    // re-run must be a no-op rather than an error.
    kernel::db::migrate(&harness.pool)
        .await
        .expect("second migrate");

    let applied_again: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_migrations")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query metadata_migrations again");
    assert_eq!(applied_again, migration_count());
}

/// The upgrade path for every deployment created by the old hand-rolled
/// `ensure_schema`: `migrate` must adopt tables that already exist rather
/// than fail, and still bring them up to the current shape.
#[tokio::test]
async fn migrate_adopts_a_database_created_before_migrations_existed() {
    let harness = empty_db().await;

    sqlx::query(
        "CREATE TABLE metadata_queue_jobs (
            id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            queue text NOT NULL DEFAULT 'default',
            job_type text NOT NULL,
            payload jsonb NOT NULL DEFAULT '{}'::jsonb,
            attempts integer NOT NULL DEFAULT 0,
            max_attempts integer NOT NULL DEFAULT 3,
            available_at timestamptz NOT NULL DEFAULT now(),
            reserved_until timestamptz,
            reserved_by text,
            last_error text,
            created_at timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(pg(&harness.pool))
    .await
    .expect("create legacy metadata_queue_jobs");

    sqlx::query(
        "CREATE TABLE metadata_users (
            id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name text NOT NULL,
            email text NOT NULL,
            email_verified boolean NOT NULL DEFAULT false,
            image text,
            created_at timestamptz NOT NULL DEFAULT now(),
            updated_at timestamptz NOT NULL DEFAULT now(),
            role text,
            banned boolean DEFAULT false,
            ban_reason text,
            ban_expires timestamptz,
            admin_since timestamptz
        )",
    )
    .execute(pg(&harness.pool))
    .await
    .expect("create legacy metadata_users");

    sqlx::query("INSERT INTO metadata_users (name, email) VALUES ('Ada', 'ada@example.com')")
        .execute(pg(&harness.pool))
        .await
        .expect("seed a pre-existing row");

    kernel::db::migrate(&harness.pool)
        .await
        .expect("migrate adopts the pre-existing tables");

    let seeded: i64 =
        sqlx::query_scalar("SELECT count(*) FROM metadata_users WHERE email = 'ada@example.com'")
            .fetch_one(pg(&harness.pool))
            .await
            .expect("query the adopted users table");
    assert_eq!(seeded, 1, "the pre-existing row must survive adoption");

    let has_batch_id: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns \
         WHERE table_name = 'metadata_queue_jobs' AND column_name = 'batch_id'",
    )
    .fetch_one(pg(&harness.pool))
    .await
    .expect("query information_schema for batch_id");
    assert_eq!(has_batch_id, 1, "migrate must add the batch_id column");

    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_migrations")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query metadata_migrations");
    assert_eq!(applied, migration_count());
}

#[tokio::test]
async fn reset_schema_rebuilds_the_schema_and_drops_its_data() {
    let harness = empty_db().await;
    kernel::db::migrate(&harness.pool).await.expect("migrate");

    sqlx::query("INSERT INTO metadata_users (name, email) VALUES ('Ada', 'ada@example.com')")
        .execute(pg(&harness.pool))
        .await
        .expect("seed a row");

    kernel::db::reset_schema(&harness.pool)
        .await
        .expect("reset_schema");

    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_users")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query the rebuilt users table");
    assert_eq!(users, 0, "reset rebuilds the table empty");

    // Proves `drop_schema` removed the tracking table too — otherwise the
    // migrator would think the baseline was already applied and reset_schema
    // would leave an empty database.
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM metadata_migrations")
        .fetch_one(pg(&harness.pool))
        .await
        .expect("query metadata_migrations after reset");
    assert_eq!(applied, migration_count());
}

#[tokio::test]
async fn reset_schema_clears_tables_charter_no_longer_creates() {
    let harness = empty_db().await;
    kernel::db::migrate(&harness.pool).await.expect("migrate");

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
            .execute(pg(&harness.pool))
            .await
            .expect("create legacy table");
    }

    kernel::db::reset_schema(&harness.pool)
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
    kernel::db::migrate(&harness.pool).await.expect("migrate");

    let manager = kernel::db::schema_manager(&harness.pool);
    manager.ensure_table("users").await.expect("ensure_table");
    sqlx::query(r#"INSERT INTO "users" (data) VALUES ('{"name":"ada"}'::jsonb)"#)
        .execute(pg(&harness.pool))
        .await
        .expect("seed the resource table");

    kernel::db::reset_schema(&harness.pool)
        .await
        .expect("reset_schema");

    let rows: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "users""#)
        .fetch_one(pg(&harness.pool))
        .await
        .expect("the resource table survives a reset");
    assert_eq!(rows, 1, "reset must not touch user resource tables");
}

#[tokio::test]
async fn migration_status_reports_everything_pending_on_an_empty_database() {
    let harness = empty_db().await;

    let status = kernel::db::migration_status(&harness.pool)
        .await
        .expect("migration_status");

    assert!(status.applied.is_empty());
    assert_eq!(
        status.pending,
        kernel::db::MIGRATOR
            .iter()
            .map(|m| m.version)
            .collect::<Vec<_>>()
    );
    assert_eq!(status.dirty, None);
    assert!(!status.is_current());

    // The check is read-only: asking must not create the tracking table.
    assert!(
        !table_exists(&harness.pool, "metadata_migrations").await,
        "migration_status must not create metadata_migrations"
    );
}

#[tokio::test]
async fn migration_status_is_current_once_migrate_has_run() {
    let harness = empty_db().await;
    kernel::db::migrate(&harness.pool).await.expect("migrate");

    let status = kernel::db::migration_status(&harness.pool)
        .await
        .expect("migration_status");

    assert_eq!(status.applied.len(), kernel::db::MIGRATOR.iter().count());
    assert!(status.pending.is_empty());
    assert_eq!(status.dirty, None);
    assert!(status.is_current());
}

#[tokio::test]
async fn migration_status_reports_a_partially_applied_database() {
    let harness = empty_db().await;
    kernel::db::migrate(&harness.pool).await.expect("migrate");

    let latest = kernel::db::MIGRATOR
        .iter()
        .map(|m| m.version)
        .max()
        .expect("at least one migration");
    sqlx::query("DELETE FROM metadata_migrations WHERE version = $1")
        .bind(latest)
        .execute(pg(&harness.pool))
        .await
        .expect("forget the latest migration");

    let status = kernel::db::migration_status(&harness.pool)
        .await
        .expect("migration_status");

    assert_eq!(status.pending, vec![latest]);
    assert!(!status.is_current());
}

#[tokio::test]
async fn migration_status_surfaces_a_migration_that_failed_partway() {
    let harness = empty_db().await;
    kernel::db::migrate(&harness.pool).await.expect("migrate");

    let latest = kernel::db::MIGRATOR
        .iter()
        .map(|m| m.version)
        .max()
        .expect("at least one migration");
    // sqlx marks a migration dirty by inserting its row with `success = false`
    // before running it; a crash mid-way leaves that row behind.
    sqlx::query("UPDATE metadata_migrations SET success = false WHERE version = $1")
        .bind(latest)
        .execute(pg(&harness.pool))
        .await
        .expect("mark the latest migration dirty");

    let status = kernel::db::migration_status(&harness.pool)
        .await
        .expect("migration_status");

    assert_eq!(status.dirty, Some(latest));
    assert!(!status.is_current());
}

async fn table_exists(pool: &Pool, name: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(format!("public.{name}"))
        .fetch_one(pg(pool))
        .await
        .expect("check table")
}
