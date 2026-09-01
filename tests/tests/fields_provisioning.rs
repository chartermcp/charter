//! Pins the DB-layer sequence a forthcoming `charter fields
//! create`/`update`/`delete` CLI will call into: `registry::Fields::create`/
//! `update`/`delete` (metadata) paired with
//! `db::Manager::ensure_data_key_index`/`drop_data_key_index` (the physical
//! per-field jsonb btree index `crates/config/src/sync.rs`'s
//! `needs_jsonb_key_index` already provisions during `charter import config`). This
//! is not an end-to-end CLI test — the `tests` crate does not depend on
//! `cli`, and everything under `crates/cli` is `pub(crate)` — it only covers
//! the sequence the CLI's handlers call into.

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

use db::{Database, FieldRow, Manager, Pool};
use integration_tests::{raw_postgres, step};
use sqlx::AssertSqlSafe;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use types::{CreateFieldInput, CreateResourceInput, UpdateFieldInput};
use uuid::Uuid;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

impl DbHarness {
    /// A fresh `registry::Resources` handle over this harness's pool. Cheap:
    /// `PgPool` clones share the underlying connection pool.
    fn resources(&self) -> registry::Resources {
        let db: Arc<dyn Database> = Arc::new(db::Postgres::new(self.pool.clone()));
        registry::Resources::new(db)
    }

    /// A fresh `registry::Fields` handle, same cheap-clone rationale as
    /// `resources()`.
    fn fields(&self) -> registry::Fields {
        let db: Arc<dyn Database> = Arc::new(db::Postgres::new(self.pool.clone()));
        registry::Fields::new(db)
    }

    fn manager(&self) -> Manager {
        Manager::new(self.pool.clone())
    }
}

/// `raw_postgres` with no extra modules — the `resources`/`fields` tables
/// are created unconditionally by `db::ensure_schema`, the same way
/// `resources_provisioning.rs` relies on it.
async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres(&[]).await;
    DbHarness {
        pool,
        _container: container,
    }
}

fn create_resource_input(name: &str) -> CreateResourceInput {
    CreateResourceInput {
        name: name.to_owned(),
        description: None,
        enabled: None,
        read_only: None,
        allow_anonymous_access: None,
    }
}

/// Fields need a parent resource with a provisioned physical table before
/// any per-field index can be created against it — mirrors what `charter
/// import` does via `upsert_resource` before it ever looks at a field.
async fn seed_resource(harness: &DbHarness, name: &str) -> db::ResourceRow {
    let resources = harness.resources();
    let manager = harness.manager();

    let row = resources
        .create(create_resource_input(name))
        .await
        .expect("create resource metadata");
    manager
        .ensure_table(&row.name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(&row.name)
        .await
        .expect("ensure_data_gin_index");
    row
}

fn create_field_input(
    resource_id: Uuid,
    name: &str,
    field_type: &str,
    unique: bool,
) -> CreateFieldInput {
    CreateFieldInput {
        resource_id,
        name: name.to_owned(),
        field_type: field_type.to_owned(),
        required: None,
        sortable: None,
        searchable: None,
        unique: Some(unique),
        display_name: None,
        description: None,
        content_type: None,
        default_value: None,
        enum_values: None,
        validations: None,
        generated_from: None,
        relations: None,
    }
}

async fn index_tablenames(pool: &sqlx::PgPool, index_name: &str) -> Vec<String> {
    sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT tablename FROM pg_indexes WHERE indexname = '{index_name}'"
    )))
    .fetch_all(pool)
    .await
    .expect("pg_indexes query succeeds")
}

async fn index_is_unique(pool: &sqlx::PgPool, index_name: &str) -> bool {
    let (is_unique,): (bool,) = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT indisunique FROM pg_index WHERE indexrelid = '\"{index_name}\"'::regclass"
    )))
    .fetch_one(pool)
    .await
    .expect("pg_index lookup succeeds");
    is_unique
}

async fn step_unique_field_provisions_a_btree_index_on_the_real_table(harness: &DbHarness) {
    step("unique_field_provisions_a_btree_index_on_the_real_table");

    let resource = seed_resource(harness, "posts").await;
    let fields = harness.fields();
    let manager = harness.manager();

    let field: FieldRow = fields
        .create(create_field_input(resource.id, "slug", "string", true))
        .await
        .expect("create field metadata");

    let index_name = manager
        .ensure_data_key_index(&resource.name, &field.name, true)
        .await
        .expect("ensure_data_key_index provisions the physical index");

    // `safe_table_name` sanitizes the whole composed `idx_..._data_...`
    // string, not just the table portion, so the real name carries a
    // `safe_table_name`, which leaves a valid identifier untouched.
    assert_eq!(index_name, "idx_posts_data_slug");

    let tablenames = index_tablenames(&harness.pool, &index_name).await;
    assert_eq!(
        tablenames,
        vec!["posts".to_owned()],
        "the btree index must exist on the real `_posts` table"
    );
}

async fn step_plain_field_provisions_nothing(harness: &DbHarness) {
    step("plain_field_provisions_nothing");

    let resource = seed_resource(harness, "comments").await;
    let fields = harness.fields();

    // Not unique, not sortable, not a relation: `needs_jsonb_key_index`
    // would say no, so `charter import config`/`fields create` never calls
    // `ensure_data_key_index` for this field. Nothing to assert against
    // `manager` — just that no such index shows up in the catalog.
    fields
        .create(create_field_input(resource.id, "body", "string", false))
        .await
        .expect("create field metadata");

    let tablenames = index_tablenames(&harness.pool, "idx_comments_data_body").await;
    assert!(
        tablenames.is_empty(),
        "a plain field must not get a physical index"
    );
}

async fn step_metadata_delete_leaves_the_index_behind(harness: &DbHarness) {
    step("metadata_delete_leaves_the_index_behind");

    let resource = seed_resource(harness, "articles").await;
    let fields = harness.fields();
    let manager = harness.manager();

    let field = fields
        .create(create_field_input(resource.id, "slug", "string", true))
        .await
        .expect("create field metadata");
    let index_name = manager
        .ensure_data_key_index(&resource.name, &field.name, true)
        .await
        .expect("ensure_data_key_index");

    let deleted = fields
        .delete(field.id)
        .await
        .expect("delete field metadata");
    assert!(
        deleted,
        "delete should report the row was found and removed"
    );

    // This is the default (non-`--purge`) CLI behavior: deleting field
    // metadata must not destroy the physical index underneath it.
    let tablenames = index_tablenames(&harness.pool, &index_name).await;
    assert_eq!(
        tablenames,
        vec!["articles".to_owned()],
        "the index must survive a metadata-only delete"
    );
}

async fn step_purge_drops_the_index(harness: &DbHarness) {
    step("purge_drops_the_index");

    let resource = seed_resource(harness, "notes").await;
    let fields = harness.fields();
    let manager = harness.manager();

    let field = fields
        .create(create_field_input(resource.id, "slug", "string", true))
        .await
        .expect("create field metadata");
    manager
        .ensure_data_key_index(&resource.name, &field.name, true)
        .await
        .expect("ensure_data_key_index");

    fields
        .delete(field.id)
        .await
        .expect("delete field metadata");
    manager
        .drop_data_key_index(&resource.name, &field.name)
        .await
        .expect("drop_data_key_index purges the physical index");

    let tablenames = index_tablenames(&harness.pool, "idx_notes_data_slug").await;
    assert!(
        tablenames.is_empty(),
        "the index must be gone after --purge"
    );
}

async fn step_drop_data_key_index_is_idempotent_and_safe_when_never_created(harness: &DbHarness) {
    step("drop_data_key_index_is_idempotent_and_safe_when_never_created");

    let resource = seed_resource(harness, "events").await;
    let manager = harness.manager();

    // No `ensure_data_key_index` call at all: this is what makes `--purge`
    // safe to run against a field whose `create` failed partway, before the
    // physical index was ever provisioned.
    manager
        .drop_data_key_index(&resource.name, "slug")
        .await
        .expect("drop_data_key_index succeeds even when the index never existed");

    manager
        .drop_data_key_index(&resource.name, "slug")
        .await
        .expect("drop_data_key_index succeeds a second time");

    let tablenames = index_tablenames(&harness.pool, "idx_events_data_slug").await;
    assert!(tablenames.is_empty());
}

async fn step_turning_unique_off_then_dropping_removes_the_index(harness: &DbHarness) {
    step("turning_unique_off_then_dropping_removes_the_index");

    let resource = seed_resource(harness, "profiles").await;
    let fields = harness.fields();
    let manager = harness.manager();

    let field = fields
        .create(create_field_input(resource.id, "slug", "string", true))
        .await
        .expect("create field metadata");
    manager
        .ensure_data_key_index(&resource.name, &field.name, true)
        .await
        .expect("ensure_data_key_index");

    fields
        .update(
            field.id,
            UpdateFieldInput {
                unique: Some(false),
                ..Default::default()
            },
        )
        .await
        .expect("update field metadata")
        .expect("field exists");

    manager
        .drop_data_key_index(&resource.name, &field.name)
        .await
        .expect("drop_data_key_index");

    let tablenames = index_tablenames(&harness.pool, "idx_profiles_data_slug").await;
    assert!(
        tablenames.is_empty(),
        "the index must be gone once uniqueness is turned off and dropped"
    );
}

async fn step_turning_unique_on_actually_upgrades_a_non_unique_index(harness: &DbHarness) {
    step("turning_unique_on_actually_upgrades_a_non_unique_index");

    let resource = seed_resource(harness, "listings").await;
    let fields = harness.fields();
    let manager = harness.manager();
    let table = db::safe_table_name(&resource.name);

    let field = fields
        .create(create_field_input(resource.id, "slug", "string", false))
        .await
        .expect("create field metadata");
    manager
        .ensure_data_key_index(&resource.name, &field.name, false)
        .await
        .expect("ensure_data_key_index (non-unique)");

    // Prove duplicates are allowed against the non-unique index.
    let insert_dup = format!(
        "INSERT INTO \"{table}\" (data) VALUES ('{{\"slug\": \"same\"}}'::jsonb), ('{{\"slug\": \"same\"}}'::jsonb)"
    );
    sqlx::query(AssertSqlSafe(insert_dup))
        .execute(&harness.pool)
        .await
        .expect("duplicate insert succeeds against a non-unique index");

    let delete_rows = format!("DELETE FROM \"{table}\"");
    sqlx::query(AssertSqlSafe(delete_rows))
        .execute(&harness.pool)
        .await
        .expect("clear rows before upgrading the index");

    // `CREATE UNIQUE INDEX IF NOT EXISTS` would silently no-op against an
    // existing non-unique index of the same name rather than upgrading it —
    // drop-then-create is what actually enforces uniqueness going forward.
    manager
        .drop_data_key_index(&resource.name, &field.name)
        .await
        .expect("drop_data_key_index");
    fields
        .update(
            field.id,
            UpdateFieldInput {
                unique: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("update field metadata")
        .expect("field exists");
    let index_name = manager
        .ensure_data_key_index(&resource.name, &field.name, true)
        .await
        .expect("ensure_data_key_index (unique)");

    assert!(
        index_is_unique(&harness.pool, &index_name).await,
        "pg_index.indisunique must reflect the upgraded uniqueness"
    );

    let insert_one =
        format!("INSERT INTO \"{table}\" (data) VALUES ('{{\"slug\": \"same\"}}'::jsonb)");
    sqlx::query(AssertSqlSafe(insert_one.clone()))
        .execute(&harness.pool)
        .await
        .expect("first insert succeeds");

    let dup_err = sqlx::query(AssertSqlSafe(insert_one))
        .execute(&harness.pool)
        .await
        .expect_err("a duplicate insert must now be rejected by the unique index");
    let message = dup_err.to_string();
    assert!(
        message.contains("duplicate key") || message.contains("unique"),
        "expected a unique-violation error, got: {message}"
    );
}

#[tokio::test]
async fn field_index_provisioning_lifecycle() {
    let harness = fresh_db().await;

    step_unique_field_provisions_a_btree_index_on_the_real_table(&harness).await;
    step_plain_field_provisions_nothing(&harness).await;
    step_metadata_delete_leaves_the_index_behind(&harness).await;
    step_purge_drops_the_index(&harness).await;
    step_drop_data_key_index_is_idempotent_and_safe_when_never_created(&harness).await;
    step_turning_unique_off_then_dropping_removes_the_index(&harness).await;
    step_turning_unique_on_actually_upgrades_a_non_unique_index(&harness).await;
}
