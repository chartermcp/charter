//! Pins the DB-layer sequence `charter resources create`/`delete` calls into:
//! `registry::Resources::create`/`delete` (metadata) paired with
//! `db::Manager::ensure_table`/`ensure_data_gin_index`/`drop_table` (the
//! physical `_<name>` jsonb table). This is not an end-to-end CLI test — the
//! `tests` crate does not depend on `cli`, and everything under
//! `crates/cli` is `pub(crate)` — it only covers the sequence the CLI's
//! `create`/`delete --purge` handlers call into, mirroring what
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
use integration_tests::raw_postgres;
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

#[tokio::test]
async fn create_then_provision_makes_the_data_table_queryable() {
    let harness = fresh_db().await;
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

#[tokio::test]
async fn provisioning_is_idempotent() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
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

#[tokio::test]
async fn metadata_delete_leaves_the_data_table_behind() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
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

    // This is the default (non-`--purge`) CLI behavior: deleting metadata
    // must not destroy the records underneath it.
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "data table must survive a metadata-only delete"
    );
}

#[tokio::test]
async fn purge_drops_the_data_table() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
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
    manager
        .drop_table(&row.name)
        .await
        .expect("drop_table purges the physical table");

    assert!(
        !manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds"),
        "data table must be gone after --purge"
    );
}

#[tokio::test]
async fn drop_table_is_idempotent() {
    let harness = fresh_db().await;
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

/// `Manager::ensure_table`/`ensure_data_gin_index`/`drop_table` all sanitize
/// their argument internally via `safe_table_name`, and the prefix it adds
/// is not idempotent: re-sanitizing an already-sanitized name doubles the
/// leading underscore. Callers must always pass the resource name, never a
/// table name a `Manager` method already returned.
#[test]
fn safe_table_name_is_not_idempotent() {
    assert_eq!(db::safe_table_name("posts"), "_posts");
    assert_eq!(
        db::safe_table_name(&db::safe_table_name("posts")),
        "__posts"
    );
}

#[tokio::test]
async fn indexing_a_returned_table_name_targets_a_missing_table() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
        .await
        .expect("create resource metadata");

    let table = manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");
    assert_eq!(table, "_posts");

    // Passing the *returned* table name back in re-sanitizes it
    // (`_posts` -> `__posts`), targeting a table that was never created.
    // `CREATE INDEX ... ON "__posts"` must fail rather than silently
    // succeed against the wrong table.
    let err = manager
        .ensure_data_gin_index(&table)
        .await
        .expect_err("indexing the returned table name must fail: `__posts` was never created");
    let message = err.to_string();
    assert!(
        message.contains("__posts"),
        "expected the missing-relation error to name `__posts`, got: {message}"
    );

    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("indexing the resource name succeeds against the real _posts table");
}

#[tokio::test]
async fn provisioning_creates_the_gin_index_on_the_real_table() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    let row = registry
        .create(create_input("posts"))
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
    // `safe_table_name` too (`idx__posts_data_gin` -> `_idx__posts_data_gin`).
    let tablenames: Vec<String> = sqlx::query_scalar(AssertSqlSafe(
        "SELECT tablename FROM pg_indexes WHERE indexname = '_idx__posts_data_gin'".to_owned(),
    ))
    .fetch_all(&harness.pool)
    .await
    .expect("pg_indexes query succeeds");

    assert_eq!(
        tablenames,
        vec!["_posts".to_owned()],
        "the GIN index must exist on the real `_posts` table"
    );
}

#[tokio::test]
async fn provisioning_uses_safe_table_name_not_a_naive_prefix() {
    let harness = fresh_db().await;
    let registry = harness.registry();
    let manager = harness.manager();

    // `Posts` passes `validation::rules::identifier` (uppercase ASCII
    // letters are alphabetic/alphanumeric), but `db::safe_table_name`
    // lowercases every character, so the physical table name diverges from
    // a naive `format!("_{name}")`.
    let row = registry
        .create(create_input("Posts"))
        .await
        .expect("create resource metadata");
    assert_eq!(row.name, "Posts", "metadata keeps the name as given");

    let table = manager.ensure_table(&row.name).await.expect("ensure_table");

    assert_eq!(table, db::safe_table_name(&row.name));
    assert_eq!(table, "_posts");
    assert_ne!(table, format!("_{}", row.name));
    assert!(
        manager
            .table_exists(&row.name)
            .await
            .expect("table_exists check succeeds")
    );
}
