//! Pins the DB-layer sequence `charter resources create`/`delete` calls into:
//! `kernel::registry::Resources::create` (metadata) paired with
//! `kernel::db::Manager::ensure_table`/`ensure_data_gin_index` (the physical
//! `_<name>` jsonb table), and `kernel::registry::Resources::delete`, which as of
//! the M8 security fix drops that physical table itself — deleting a
//! resource is irreversible. This is not an end-to-end CLI test — the
//! `tests` crate does not depend on `cli`, and everything under
//! `crates/cli` is `pub(crate)` — it only covers the sequence the CLI's
//! `create`/`delete` handlers call into, mirroring what
//! `crates/config/src/sync.rs` already does for `charter import config`.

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

use integration_tests::{raw_postgres, step};
use kernel::db::{Database, Manager, Pool};
use kernel::types::CreateResourceInput;
use sqlx::AssertSqlSafe;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

impl DbHarness {
    /// A fresh `kernel::registry::Resources` handle over this harness's pool. Cheap:
    /// `PgPool` clones share the underlying connection pool.
    fn registry(&self) -> kernel::registry::Resources {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::Resources::new(db)
    }

    fn manager(&self) -> Manager {
        Manager::new(self.pool.as_postgres().expect("pg").clone())
    }
}

/// `raw_postgres` with no extra modules — the `resources` table (and its
/// `fields`/`permissions` siblings) are created unconditionally by
/// `kernel::db::ensure_schema`, the same way `mcp_tools.rs` relies on it.
async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres().await;
    DbHarness {
        pool,
        _container: container,
    }
}

fn create_input(name: &str) -> CreateResourceInput {
    CreateResourceInput {
        name: name.to_owned(),
        description: None,
        enabled: None,
        read_only: None,
        allow_anonymous_access: None,
    }
}

async fn step_create_then_provision_makes_the_data_table_queryable(harness: &DbHarness) {
    step("create_then_provision_makes_the_data_table_queryable");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
        .await
        .expect("create resource metadata");
    assert_eq!(row.name, "posts");

    let table = manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("ensure_data_gin_index succeeds on the freshly created table");

    assert_eq!(table, "posts");
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "physical table should exist after ensure_table"
    );

    // A real SELECT, not just a catalog lookup, so this proves the table is
    // actually usable, not merely listed in information_schema.
    let count: i64 =
        sqlx::query_scalar(AssertSqlSafe(format!(r#"SELECT count(*) FROM "{table}""#)))
            .fetch_one(harness.pool.as_postgres().expect("pg"))
            .await
            .expect("select against the provisioned table succeeds");
    assert_eq!(count, 0);
}

async fn step_provisioning_is_idempotent(harness: &DbHarness) {
    step("provisioning_is_idempotent");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("comments"))
        .await
        .expect("create resource metadata");

    // The CLI's documented recovery path for a partial `create` failure is
    // "re-run `charter import config`", which re-runs exactly these two calls
    // against an already-provisioned table.
    let first_table = manager
        .ensure_table(&row.name)
        .await
        .expect("first ensure_table");
    let first_index = manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("first ensure_data_gin_index");

    let second_table = manager
        .ensure_table(&row.name)
        .await
        .expect("second ensure_table succeeds against an existing table");
    let second_index = manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("second ensure_data_gin_index succeeds against an existing index");

    assert_eq!(first_table, second_table);
    assert_eq!(first_index, second_index);
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds")
    );
}

async fn step_metadata_delete_drops_the_data_table(harness: &DbHarness) {
    step("metadata_delete_drops_the_data_table");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("articles"))
        .await
        .expect("create resource metadata");
    manager.ensure_table(&row.name).await.expect("ensure_table");
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("ensure_data_gin_index");

    let deleted = registry
        .delete(row.id)
        .await
        .expect("delete resource metadata");
    assert!(
        deleted,
        "delete should report the row was found and removed"
    );

    // M8 security fix: delete now drops the physical table too, so a later
    // resource created under the same name can't resurrect these rows under
    // its own permission model via `ensure_table`'s `CREATE TABLE IF NOT
    // EXISTS`.
    assert!(
        !manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "data table must not survive a delete"
    );
}

async fn step_purge_after_delete_is_a_harmless_noop(harness: &DbHarness) {
    step("purge_after_delete_is_a_harmless_noop");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("notes"))
        .await
        .expect("create resource metadata");
    manager.ensure_table(&row.name).await.expect("ensure_table");
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("ensure_data_gin_index");

    registry
        .delete(row.id)
        .await
        .expect("delete resource metadata");

    // The CLI's `--purge` flag still calls `drop_table` explicitly after
    // `kernel::registry::Resources::delete`; since delete already dropped the table,
    // this must stay a harmless no-op rather than start erroring.
    manager
        .drop_table(&row.name)
        .await
        .expect("drop_table stays idempotent when delete already dropped the table");

    assert!(
        !manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "data table must be gone"
    );
}

async fn step_delete_then_recreate_does_not_resurrect_old_rows(harness: &DbHarness) {
    step("delete_then_recreate_does_not_resurrect_old_rows");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("leads"))
        .await
        .expect("create resource metadata");
    let table = manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");

    sqlx::query(AssertSqlSafe(format!(
        r#"INSERT INTO "{table}" (data) VALUES ('{{"secret": "old-permission-model"}}'::jsonb)"#
    )))
    .execute(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("seed a row into the physical table");

    registry
        .delete(row.id)
        .await
        .expect("delete resource metadata");

    // Recreate a resource under the same name: `ensure_table`'s `CREATE
    // TABLE IF NOT EXISTS` must provision a genuinely fresh table, not reuse
    // the dropped one's leftover rows under the new resource's permission
    // model.
    let recreated = registry
        .create(create_input("leads"))
        .await
        .expect("recreate resource metadata under the same name");
    let recreated_table = manager
        .ensure_table(&recreated.name)
        .await
        .expect("ensure_table for the recreated resource");
    assert_eq!(
        recreated_table, table,
        "same name maps to the same physical table name"
    );

    let rows: Vec<(uuid::Uuid,)> = sqlx::query_as(AssertSqlSafe(format!(
        r#"SELECT id FROM "{recreated_table}""#
    )))
    .fetch_all(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("select against the recreated table succeeds");
    assert!(
        rows.is_empty(),
        "recreated resource's row list must be empty, got {rows:?}"
    );
}

async fn step_drop_table_is_idempotent(harness: &DbHarness) {
    step("drop_table_is_idempotent");

    let manager = harness.manager();

    // No `create`/`ensure_table` at all: this is what makes `--purge` safe
    // to run against a resource whose `create` failed partway, before the
    // data table was ever provisioned.
    manager
        .drop_table("never_created")
        .await
        .expect("drop_table succeeds even when the table never existed");
    assert!(
        !manager
            .table_exists("never_created")
            .await
            .expect("table_exists check succeeds")
    );
}

/// `safe_table_name` is idempotent, so a name a `Manager` method returned is
/// as good an argument as the resource name it came from. This used to be the
/// opposite: the old unconditional `_` prefix turned `_events` into `__events`
/// and quietly targeted a table that was never created.
async fn step_a_returned_table_name_can_be_fed_back_in(harness: &DbHarness) {
    step("a_returned_table_name_can_be_fed_back_in");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("events"))
        .await
        .expect("create resource metadata");

    let table = manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");
    assert_eq!(table, "events");
    assert_eq!(
        manager.ensure_table(&table).await.expect("re-ensure_table"),
        table
    );

    // Both spellings must reach the same relation, not two.
    let from_name = manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("indexing by resource name succeeds");
    let from_table = manager
        .ensure_data_gin_index(&table)
        .await
        .expect("indexing by returned table name succeeds");
    assert_eq!(from_name, from_table);

    let tables: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = 'idx_events_data_gin'".to_owned(),
    ))
    .fetch_all(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("pg_indexes query succeeds");
    assert_eq!(tables, vec!["events".to_owned()]);
}

async fn step_provisioning_creates_the_gin_index_on_the_real_table(harness: &DbHarness) {
    step("provisioning_creates_the_gin_index_on_the_real_table");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("profiles"))
        .await
        .expect("create resource metadata");

    manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("ensure_data_gin_index succeeds on the freshly created table");

    // Pin the positive case end to end via the actual catalog state, not
    // just "the call returned Ok". The index name itself goes through
    // `safe_table_name` too, which leaves a valid identifier untouched.
    let tablenames: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = 'idx_profiles_data_gin'".to_owned(),
    ))
    .fetch_all(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("pg_indexes query succeeds");

    assert_eq!(
        tablenames,
        vec!["profiles".to_owned()],
        "the GIN index must exist on the real `_profiles` table"
    );
}

/// A resource name can no longer overflow the identifier limit on its own —
/// `NAME_MAX` and `safe_table_name`'s cap are both 63 — but a composed index
/// name still can, so the truncate-and-hash path stays reachable through
/// `ensure_data_key_index`.
async fn step_a_composed_index_name_is_truncated_not_rejected(harness: &DbHarness) {
    step("a_composed_index_name_is_truncated_not_rejected");

    let registry = harness.registry();
    let manager = harness.manager();

    let name = "a".repeat(63);
    let row = registry
        .create(create_input(&name))
        .await
        .expect("create resource metadata");

    let table = manager.ensure_table(&row.name).await.expect("ensure_table");
    assert_eq!(table, row.name, "a 63-byte name needs no truncation");

    // `idx_{table}_data_{key}` is well past 63 bytes.
    let index = manager
        .ensure_data_key_index(&row.name, "slug", false)
        .await
        .expect("ensure_data_key_index");
    assert_eq!(index, Manager::data_key_index_name(&row.name, "slug"));
    assert_eq!(index.len(), 63, "truncated to the identifier limit");

    let tables: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = $1".to_owned(),
    ))
    .bind(&index)
    .fetch_all(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("pg_indexes query succeeds");
    assert_eq!(tables, vec![table]);
}

/// Uppercase used to be accepted here, and `safe_table_name` lowercases, so
/// `Listings` and `listings` would have shared one physical table — each
/// reading the other's rows, and either one's delete dropping both.
async fn step_an_uppercase_name_is_refused_before_it_can_share_a_table(harness: &DbHarness) {
    step("an_uppercase_name_is_refused_before_it_can_share_a_table");

    let registry = harness.registry();

    registry
        .create(create_input("listings"))
        .await
        .expect("the lowercase name is fine");

    let err = registry
        .create(create_input("Listings"))
        .await
        .expect_err("`Listings` would map onto `listings`");

    assert!(
        format!("{err:?}").contains("not_lowercase"),
        "expected a name validation error, got {err:?}"
    );
}

/// A resource's data table is its name verbatim, so `metadata_users` would
/// mount onto the auth table — reads returning operator records, and the
/// resource's deletion dropping it.
async fn step_a_metadata_prefixed_name_is_refused(harness: &DbHarness) {
    step("a_metadata_prefixed_name_is_refused");

    let registry = harness.registry();

    let err = registry
        .create(create_input("metadata_users"))
        .await
        .expect_err("`metadata_users` would mount onto Charter's auth table");

    assert!(
        format!("{err:?}").contains("reserved_prefix"),
        "expected a name validation error, got {err:?}"
    );

    // And the layer below validation refuses it too.
    let err = harness
        .manager()
        .ensure_table("metadata_users")
        .await
        .expect_err("db refuses DDL in its own namespace");
    assert!(
        matches!(err, kernel::db::Error::ReservedTableName(_)),
        "expected ReservedTableName, got {err:?}"
    );
}

async fn step_create_alone_provisions_the_data_table(harness: &DbHarness) {
    step("create_alone_provisions_the_data_table");

    let registry = harness.registry();
    let manager = harness.manager();

    // No `ensure_table` call: `kernel::registry::Resources::create` must leave a
    // usable table behind on its own. Front doors that aren't the CLI or the
    // config importer — MCP `create_resource`, `POST /registry/resources`
    // — have no `Manager`, and used to leave a resource whose every read
    // failed with a 500.
    let row = registry
        .create(create_input("invoices"))
        .await
        .expect("create resource metadata");

    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "create alone must provision the physical table"
    );

    let count: i64 = sqlx::query_scalar(AssertSqlSafe(
        r#"SELECT count(*) FROM "invoices""#.to_owned(),
    ))
    .fetch_one(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("select against the table create provisioned succeeds");
    assert_eq!(count, 0);

    let tablenames: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = 'idx_invoices_data_gin'".to_owned(),
    ))
    .fetch_all(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("pg_indexes query succeeds");
    assert_eq!(
        tablenames,
        vec!["invoices".to_owned()],
        "create must provision the GIN index too"
    );
}

async fn step_create_provisions_a_disabled_resource_too(harness: &DbHarness) {
    step("create_provisions_a_disabled_resource_too");

    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(CreateResourceInput {
            enabled: Some(false),
            ..create_input("drafts")
        })
        .await
        .expect("create disabled resource metadata");
    assert!(!row.enabled);

    // Provisioning up front is what makes enabling it later a metadata-only
    // change, with no second DDL step for a caller to forget.
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "a disabled resource still gets its table"
    );
}

async fn step_enabling_an_unprovisioned_resource_creates_its_table(harness: &DbHarness) {
    step("enabling_an_unprovisioned_resource_creates_its_table");

    let registry = harness.registry();
    let manager = harness.manager();

    // The config importer skips DDL for disabled resources, so a resource
    // can reach the registry without a table. Enabling it is the other
    // moment the table becomes necessary.
    let row = registry
        .create(CreateResourceInput {
            enabled: Some(false),
            ..create_input("archived")
        })
        .await
        .expect("create disabled resource metadata");
    manager
        .drop_table(&row.name)
        .await
        .expect("drop the table to mimic an importer-created disabled resource");

    let updated = registry
        .update(
            row.id,
            kernel::types::UpdateResourceInput {
                enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("enable the resource")
        .expect("row exists");
    assert!(updated.enabled);

    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "enabling a resource must provision its table"
    );
}

#[tokio::test]
async fn resource_table_provisioning_lifecycle() {
    let harness = fresh_db().await;

    step_create_alone_provisions_the_data_table(&harness).await;
    step_create_provisions_a_disabled_resource_too(&harness).await;
    step_enabling_an_unprovisioned_resource_creates_its_table(&harness).await;
    step_create_then_provision_makes_the_data_table_queryable(&harness).await;
    step_provisioning_is_idempotent(&harness).await;
    step_metadata_delete_drops_the_data_table(&harness).await;
    step_purge_after_delete_is_a_harmless_noop(&harness).await;
    step_delete_then_recreate_does_not_resurrect_old_rows(&harness).await;
    step_drop_table_is_idempotent(&harness).await;
    step_a_returned_table_name_can_be_fed_back_in(&harness).await;
    step_provisioning_creates_the_gin_index_on_the_real_table(&harness).await;
    step_a_composed_index_name_is_truncated_not_rejected(&harness).await;
    step_a_metadata_prefixed_name_is_refused(&harness).await;
    step_an_uppercase_name_is_refused_before_it_can_share_a_table(&harness).await;
}
