//! Pins the DB-layer sequence `charter resources create`/`delete` calls into:
//! `registry::Resources::create` (metadata) paired with
//! `db::Manager::ensure_table`/`ensure_data_gin_index` (the physical
//! `_<name>` jsonb table), and `registry::Resources::delete`, which as of
//! the M8 security fix drops that physical table itself — deleting a
//! resource is irreversible. This is not an end-to-end CLI test — the
//! `tests` crate does not depend on `cli`, and everything under
//! `crates/cli` is `pub(crate)` — it only covers the sequence the CLI's
//! `create`/`delete` handlers call into, mirroring what
//! `crates/config/src/sync.rs` already does for `charter import`.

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

use db::{Database, Manager, Pool};
use integration_tests::{raw_postgres, step};
use sqlx::AssertSqlSafe;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use types::CreateResourceInput;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

impl DbHarness {
    /// A fresh `registry::Resources` handle over this harness's pool. Cheap:
    /// `PgPool` clones share the underlying connection pool.
    fn registry(&self) -> registry::Resources {
        let db: Arc<dyn Database> = Arc::new(db::Postgres::new(self.pool.clone()));
        registry::Resources::new(db)
    }

    fn manager(&self) -> Manager {
        Manager::new(self.pool.clone())
    }
}

/// `raw_postgres` with no extra modules — the `resources` table (and its
/// `fields`/`permissions` siblings) are created unconditionally by
/// `db::ensure_schema`, the same way `mcp_tools.rs` relies on it.
async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres(&[]).await;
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

    assert_eq!(table, "_posts");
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
            .fetch_one(&harness.pool)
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
    // "re-run `charter import`", which re-runs exactly these two calls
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
    // `registry::Resources::delete`; since delete already dropped the table,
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
    .execute(&harness.pool)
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
    .fetch_all(&harness.pool)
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

async fn step_indexing_a_returned_table_name_targets_a_missing_table(harness: &DbHarness) {
    step("indexing_a_returned_table_name_targets_a_missing_table");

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
    assert_eq!(table, "_events");

    // Passing the *returned* table name back in re-sanitizes it
    // (`_events` -> `__events`), targeting a table that was never created.
    // `CREATE INDEX ... ON "__events"` must fail rather than silently
    // succeed against the wrong table.
    let err = manager
        .ensure_data_gin_index(&table)
        .await
        .expect_err("indexing the returned table name must fail: `__events` was never created");
    let message = err.to_string();
    assert!(
        message.contains("__events"),
        "expected the missing-relation error to name `__events`, got: {message}"
    );

    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("indexing the resource name succeeds against the real _events table");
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
    // `safe_table_name` too (`idx__profiles_data_gin` -> `_idx__profiles_data_gin`).
    let tablenames: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = '_idx__profiles_data_gin'".to_owned(),
    ))
    .fetch_all(&harness.pool)
    .await
    .expect("pg_indexes query succeeds");

    assert_eq!(
        tablenames,
        vec!["_profiles".to_owned()],
        "the GIN index must exist on the real `_profiles` table"
    );
}

async fn step_provisioning_uses_safe_table_name_not_a_naive_prefix(harness: &DbHarness) {
    step("provisioning_uses_safe_table_name_not_a_naive_prefix");

    let registry = harness.registry();
    let manager = harness.manager();

    // A name at the length limit still passes validation, but `_` + 63 chars
    // is over the Postgres identifier limit, so `db::safe_table_name`
    // truncates and appends a hash — diverging from a naive
    // `format!("_{name}")`.
    let name = "a".repeat(63);
    let row = registry
        .create(create_input(&name))
        .await
        .expect("create resource metadata");

    let table = manager.ensure_table(&row.name).await.expect("ensure_table");

    assert_eq!(table, db::safe_table_name(&row.name));
    assert_ne!(table, format!("_{}", row.name));
    assert_eq!(table.len(), 63, "truncated to the identifier limit");
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds")
    );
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
        .expect_err("`Listings` would map onto `_listings`");

    assert!(
        format!("{err:?}").contains("not_lowercase"),
        "expected a name validation error, got {err:?}"
    );
}

async fn step_create_alone_provisions_the_data_table(harness: &DbHarness) {
    step("create_alone_provisions_the_data_table");

    let registry = harness.registry();
    let manager = harness.manager();

    // No `ensure_table` call: `registry::Resources::create` must leave a
    // usable table behind on its own. Front doors that aren't the CLI or the
    // config importer — MCP `create_resource`, `POST /v1/metadata/resources`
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
        r#"SELECT count(*) FROM "_invoices""#.to_owned(),
    ))
    .fetch_one(&harness.pool)
    .await
    .expect("select against the table create provisioned succeeds");
    assert_eq!(count, 0);

    let tablenames: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = '_idx__invoices_data_gin'".to_owned(),
    ))
    .fetch_all(&harness.pool)
    .await
    .expect("pg_indexes query succeeds");
    assert_eq!(
        tablenames,
        vec!["_invoices".to_owned()],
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
            types::UpdateResourceInput {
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
    step_indexing_a_returned_table_name_targets_a_missing_table(&harness).await;
    step_provisioning_creates_the_gin_index_on_the_real_table(&harness).await;
    step_provisioning_uses_safe_table_name_not_a_naive_prefix(&harness).await;
    step_an_uppercase_name_is_refused_before_it_can_share_a_table(&harness).await;
}
