//! Pins the DB-layer sequence a `charter fields`/`charter resources
//! attach|update-field|detach` CLI calls into: `kernel::registry::Fields::create`
//! (a reusable, resource-agnostic definition, which provisions nothing) paired
//! with `kernel::registry::ResourceFields::attach`/`update`/`detach` (the per-resource
//! binding, which is what actually provisions/syncs/drops the physical
//! per-field jsonb btree index `crates/config/src/sync.rs`'s
//! `needs_data_key_index` also gates during `charter import config`). This is
//! not an end-to-end CLI test — the `tests` crate does not depend on `cli`,
//! and everything under `crates/cli` is `pub(crate)` — it only covers the
//! sequence the CLI's handlers call into.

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
use kernel::db::{Database, FieldRow, Manager, Pool};
use kernel::types::{
    AttachFieldInput, CreateFieldInput, CreateResourceInput, UpdateResourceFieldInput,
};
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
    fn resources(&self) -> kernel::registry::Resources {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::Resources::new(db)
    }

    /// A fresh `kernel::registry::Fields` handle (definitions only), same cheap-clone
    /// rationale as `resources()`.
    fn fields(&self) -> kernel::registry::Fields {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::Fields::new(db)
    }

    /// A fresh `kernel::registry::ResourceFields` handle (bindings), same cheap-clone
    /// rationale as `resources()`.
    fn resource_fields(&self) -> kernel::registry::ResourceFields {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::ResourceFields::new(db)
    }

    fn manager(&self) -> Manager {
        Manager::new(self.pool.as_postgres().expect("pg").clone())
    }
}

/// `raw_postgres` with no extra modules — the `resources`/`fields`/
/// `resource_fields` tables are created unconditionally by
/// `kernel::db::ensure_schema`, the same way `resources_provisioning.rs` relies on it.
async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres().await;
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

/// Fields need a parent resource with a provisioned physical table before any
/// per-field index can be created against it — mirrors what `charter import`
/// does via `upsert_resource` before it ever looks at a field.
async fn seed_resource(harness: &DbHarness, name: &str) -> kernel::db::ResourceRow {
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

fn create_field_input(name: &str, field_type: &str) -> CreateFieldInput {
    CreateFieldInput {
        name: name.to_owned(),
        field_type: field_type.to_owned(),
        display_name: None,
        description: None,
        content_type: None,
        enum_values: None,
        relations: None,
    }
}

fn attach_input(field_id: uuid::Uuid, unique: bool, sortable: bool) -> AttachFieldInput {
    AttachFieldInput {
        field: field_id.to_string(),
        required: None,
        sortable: Some(sortable),
        searchable: None,
        unique: Some(unique),
        default_value: None,
        validations: None,
        generated_from: None,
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

/// Every index name ending in `_data_{key}`, regardless of which table it's
/// on — used where no resource (and thus no table name) is in play yet.
async fn index_names_ending_in(pool: &sqlx::PgPool, key: &str) -> Vec<String> {
    sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT indexname FROM pg_indexes WHERE indexname LIKE '%\\_data\\_{key}' ESCAPE '\\'"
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

async fn step_definition_create_provisions_nothing(harness: &DbHarness) {
    step("definition_create_provisions_nothing");

    let fields = harness.fields();
    let field: FieldRow = fields
        .create(create_field_input("headline", "string"))
        .await
        .expect("create field definition");

    // A definition has no resource, so there's nothing `needs_data_key_index`
    // could even target yet — no index of any name should exist for it.
    let indexes = index_names_ending_in(harness.pool.as_postgres().expect("pg"), &field.name).await;
    assert!(
        indexes.is_empty(),
        "a bare definition must not provision any physical index"
    );
}

async fn step_unique_field_provisions_a_btree_index_on_the_real_table(harness: &DbHarness) {
    step("unique_field_provisions_a_btree_index_on_the_real_table");

    let resource = seed_resource(harness, "posts").await;
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();

    let field = fields
        .create(create_field_input("slug", "string"))
        .await
        .expect("create field definition");
    let binding = resource_fields
        .attach(&resource.name, attach_input(field.id, true, false))
        .await
        .expect("attach binding");
    assert!(binding.is_unique);

    let index_name = Manager::data_key_index_name(&resource.name, &field.name);
    assert_eq!(index_name, "idx_posts_data_slug");

    let tablenames = index_tablenames(harness.pool.as_postgres().expect("pg"), &index_name).await;
    assert_eq!(
        tablenames,
        vec!["posts".to_owned()],
        "the btree index must exist on the real `posts` table"
    );
    assert!(
        index_is_unique(harness.pool.as_postgres().expect("pg"), &index_name).await,
        "attach with unique: true must provision a UNIQUE index"
    );
}

async fn step_plain_binding_provisions_nothing(harness: &DbHarness) {
    step("plain_binding_provisions_nothing");

    let resource = seed_resource(harness, "comments").await;
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();

    let field = fields
        .create(create_field_input("body", "string"))
        .await
        .expect("create field definition");

    // Not unique, not sortable, not a relation: `needs_data_key_index` says
    // no, so attach never provisions a physical index for it.
    resource_fields
        .attach(&resource.name, attach_input(field.id, false, false))
        .await
        .expect("attach binding");

    let tablenames = index_tablenames(
        harness.pool.as_postgres().expect("pg"),
        "idx_comments_data_body",
    )
    .await;
    assert!(
        tablenames.is_empty(),
        "a plain binding must not get a physical index"
    );
}

async fn step_detach_drops_the_index(harness: &DbHarness) {
    step("detach_drops_the_index");

    let resource = seed_resource(harness, "notes").await;
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();

    let field = fields
        .create(create_field_input("handle", "string"))
        .await
        .expect("create field definition");
    resource_fields
        .attach(&resource.name, attach_input(field.id, true, false))
        .await
        .expect("attach binding");

    let index_name = Manager::data_key_index_name(&resource.name, &field.name);
    assert_eq!(
        index_tablenames(harness.pool.as_postgres().expect("pg"), &index_name).await,
        vec!["notes".to_owned()],
        "the index must exist right after attach"
    );

    let detached = resource_fields
        .detach(&resource.name, &field.id.to_string())
        .await
        .expect("detach binding");
    assert!(detached, "detach should report the binding was found");

    let tablenames = index_tablenames(harness.pool.as_postgres().expect("pg"), &index_name).await;
    assert!(
        tablenames.is_empty(),
        "detach must unconditionally drop the physical index"
    );
}

async fn step_turning_unique_off_removes_the_index(harness: &DbHarness) {
    step("turning_unique_off_removes_the_index");

    let resource = seed_resource(harness, "profiles").await;
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();

    let field = fields
        .create(create_field_input("nickname", "string"))
        .await
        .expect("create field definition");
    resource_fields
        .attach(&resource.name, attach_input(field.id, true, false))
        .await
        .expect("attach binding");

    resource_fields
        .update(
            &resource.name,
            &field.id.to_string(),
            UpdateResourceFieldInput {
                unique: Some(false),
                ..Default::default()
            },
        )
        .await
        .expect("update binding")
        .expect("binding exists");

    let index_name = Manager::data_key_index_name(&resource.name, &field.name);
    let tablenames = index_tablenames(harness.pool.as_postgres().expect("pg"), &index_name).await;
    assert!(
        tablenames.is_empty(),
        "turning uniqueness off (with sortable also false) must drop the index"
    );
}

async fn step_turning_unique_on_actually_upgrades_a_non_unique_index(harness: &DbHarness) {
    step("turning_unique_on_actually_upgrades_a_non_unique_index");

    let resource = seed_resource(harness, "listings").await;
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();
    let table = kernel::db::safe_table_name(&resource.name);

    let field = fields
        .create(create_field_input("sku", "string"))
        .await
        .expect("create field definition");
    // `sortable: true` alone is enough for `needs_data_key_index` to want a
    // (non-unique) index, so attach provisions one to upgrade below.
    resource_fields
        .attach(&resource.name, attach_input(field.id, false, true))
        .await
        .expect("attach binding");

    let index_name = Manager::data_key_index_name(&resource.name, &field.name);
    assert!(
        !index_is_unique(harness.pool.as_postgres().expect("pg"), &index_name).await,
        "a sortable-only binding must provision a non-unique index"
    );

    // Prove duplicates are allowed against the non-unique index.
    let insert_dup = format!(
        "INSERT INTO \"{table}\" (data) VALUES ('{{\"sku\": \"same\"}}'::jsonb), ('{{\"sku\": \"same\"}}'::jsonb)"
    );
    sqlx::query(AssertSqlSafe(insert_dup))
        .execute(harness.pool.as_postgres().expect("pg"))
        .await
        .expect("duplicate insert succeeds against a non-unique index");

    let delete_rows = format!("DELETE FROM \"{table}\"");
    sqlx::query(AssertSqlSafe(delete_rows))
        .execute(harness.pool.as_postgres().expect("pg"))
        .await
        .expect("clear rows before upgrading the index");

    // `CREATE UNIQUE INDEX IF NOT EXISTS` would silently no-op against an
    // existing non-unique index of the same name rather than upgrading it —
    // `sync_data_key_index`'s drop-then-create is what actually enforces
    // uniqueness going forward.
    resource_fields
        .update(
            &resource.name,
            &field.id.to_string(),
            UpdateResourceFieldInput {
                unique: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("update binding")
        .expect("binding exists");

    assert!(
        index_is_unique(harness.pool.as_postgres().expect("pg"), &index_name).await,
        "pg_index.indisunique must reflect the upgraded uniqueness"
    );

    let insert_one =
        format!("INSERT INTO \"{table}\" (data) VALUES ('{{\"sku\": \"same\"}}'::jsonb)");
    sqlx::query(AssertSqlSafe(insert_one.clone()))
        .execute(harness.pool.as_postgres().expect("pg"))
        .await
        .expect("first insert succeeds");

    let dup_err = sqlx::query(AssertSqlSafe(insert_one))
        .execute(harness.pool.as_postgres().expect("pg"))
        .await
        .expect_err("a duplicate insert must now be rejected by the unique index");
    let message = dup_err.to_string();
    assert!(
        message.contains("duplicate key") || message.contains("unique"),
        "expected a unique-violation error, got: {message}"
    );
}

async fn step_drop_data_key_index_is_idempotent_and_safe_when_never_created(harness: &DbHarness) {
    step("drop_data_key_index_is_idempotent_and_safe_when_never_created");

    let resource = seed_resource(harness, "events").await;
    let manager = harness.manager();

    // No attach call at all: this is what makes detach safe to run against a
    // binding whose attach failed partway, before the physical index was
    // ever provisioned.
    manager
        .drop_data_key_index(&resource.name, "slug")
        .await
        .expect("drop_data_key_index succeeds even when the index never existed");

    manager
        .drop_data_key_index(&resource.name, "slug")
        .await
        .expect("drop_data_key_index succeeds a second time");

    let tablenames = index_tablenames(
        harness.pool.as_postgres().expect("pg"),
        "idx_events_data_slug",
    )
    .await;
    assert!(tablenames.is_empty());
}

#[tokio::test]
async fn resource_field_index_provisioning_lifecycle() {
    let harness = fresh_db().await;

    step_definition_create_provisions_nothing(&harness).await;
    step_unique_field_provisions_a_btree_index_on_the_real_table(&harness).await;
    step_plain_binding_provisions_nothing(&harness).await;
    step_detach_drops_the_index(&harness).await;
    step_turning_unique_off_removes_the_index(&harness).await;
    step_turning_unique_on_actually_upgrades_a_non_unique_index(&harness).await;
    step_drop_data_key_index_is_idempotent_and_safe_when_never_created(&harness).await;
}
