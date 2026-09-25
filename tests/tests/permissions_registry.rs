//! Pins the exact `kernel::registry::Permissions` sequence a forthcoming `charter
//! permissions` CLI will call into: `create`/`get`/`list`/`update`/`delete`
//! over `kernel::db::Permissions`. Unlike fields (`fields_provisioning.rs`),
//! permissions have zero physical footprint — no index, no DDL, nothing to
//! provision or drop — so this harness carries no `kernel::db::Manager` at all.
//! This is not an end-to-end CLI test — the `tests` crate does not depend
//! on `cli`, and everything under `crates/cli` is `pub(crate)` — it only
//! covers the sequence the CLI's handlers call into.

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
use kernel::db::{Database, PermissionsFilter, Pool, ResourceRow};
use kernel::types::{
    AttachFieldInput, CreateFieldInput, CreatePermissionInput, CreateResourceInput, Patch,
    UpdatePermissionInput,
};
use serde_json::json;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;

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

    /// A fresh `kernel::registry::Permissions` handle, same cheap-clone rationale as
    /// `resources()`.
    fn permissions(&self) -> kernel::registry::Permissions {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::Permissions::new(db)
    }

    fn fields(&self) -> kernel::registry::Fields {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::Fields::new(db)
    }

    fn resource_fields(&self) -> kernel::registry::ResourceFields {
        let db: Arc<dyn Database> = kernel::db::database_for_pool(&self.pool, otel::noop());
        kernel::registry::ResourceFields::new(db)
    }
}

/// `raw_postgres` with no extra modules — the `resources`/`permissions`
/// tables are created unconditionally by `kernel::db::ensure_schema`, the same way
/// `fields_provisioning.rs` relies on it.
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

/// Permissions need a parent resource row to satisfy the `resource_id`
/// foreign key, but — unlike `fields_provisioning.rs`'s `seed_resource` —
/// nothing physical: no `ensure_table`, no `ensure_data_gin_index`.
/// Permissions never touch the data table. Field names in `fields` /
/// `filters` / `checks` must still be bound to the resource.
async fn seed_resource(harness: &DbHarness, name: &str) -> ResourceRow {
    let row = harness
        .resources()
        .create(create_resource_input(name))
        .await
        .expect("create resource metadata");
    bind_permission_fields(harness, &row.name).await;
    row
}

fn create_field_input(name: &str) -> CreateFieldInput {
    CreateFieldInput {
        name: name.to_owned(),
        field_type: "string".to_owned(),
        display_name: None,
        description: None,
        content_type: None,
        enum_values: None,
        relations: None,
    }
}

fn attach_input(field_id: Uuid) -> AttachFieldInput {
    AttachFieldInput {
        field: field_id.to_string(),
        required: None,
        sortable: None,
        searchable: None,
        unique: None,
        default_value: None,
        validations: None,
        generated_from: None,
    }
}

/// Bind the field names this file's permission rows refer to. Definitions
/// are global, so the same `title`/`body`/`owner_id`/`status` rows are
/// reused across resources.
async fn bind_permission_fields(harness: &DbHarness, resource_name: &str) {
    let fields = harness.fields();
    let resource_fields = harness.resource_fields();
    let existing = fields.list().await.expect("list field definitions");
    for name in ["title", "body", "owner_id", "status"] {
        let field_id = match existing.iter().find(|f| f.name == name) {
            Some(row) => row.id,
            None => {
                fields
                    .create(create_field_input(name))
                    .await
                    .expect("create field definition")
                    .id
            }
        };
        resource_fields
            .attach(resource_name, attach_input(field_id))
            .await
            .expect("attach field");
    }
}

fn create_permission_input(resource_id: Uuid, role: &str, action: &str) -> CreatePermissionInput {
    CreatePermissionInput {
        resource_id,
        role: role.to_owned(),
        action: action.to_owned(),
        fields: vec!["id".to_owned()],
        filters: None,
        checks: None,
    }
}

fn ids(rows: &[kernel::db::PermissionRow]) -> Vec<Uuid> {
    rows.iter().map(|r| r.id).collect()
}

/// Restricts `rows` to just the ids in `expected`, preserving `rows`'
/// order. Lets a list assertion pin relative ordering among ids this step
/// seeded without being thrown off by permissions other chained steps left
/// behind in the shared database.
fn subset_ids(rows: &[kernel::db::PermissionRow], expected: &[Uuid]) -> Vec<Uuid> {
    rows.iter()
        .map(|r| r.id)
        .filter(|id| expected.contains(id))
        .collect()
}

async fn step_create_then_get_round_trips_fields_filters_and_checks(harness: &DbHarness) {
    step("create_then_get_round_trips_fields_filters_and_checks");

    let resource = seed_resource(harness, "posts_roundtrip").await;
    let permissions = harness.permissions();

    let filters = vec![json!({ "field": "owner_id", "operator": "eq", "claim": "id" })];
    let checks = vec![json!({ "field": "status", "operator": "eq", "value": "published" })];

    let created = permissions
        .create(CreatePermissionInput {
            resource_id: resource.id,
            role: "editor".to_owned(),
            action: "update".to_owned(),
            fields: vec!["title".to_owned(), "body".to_owned()],
            filters: Some(filters.clone()),
            checks: Some(checks.clone()),
        })
        .await
        .expect("create permission");

    let fetched = permissions
        .get(created.id)
        .await
        .expect("get permission")
        .expect("permission exists");

    assert_eq!(fetched.resource_id, resource.id);
    assert_eq!(fetched.role, "editor");
    assert_eq!(fetched.action, "update");
    assert_eq!(fetched.fields, json!(["title", "body"]));
    assert_eq!(fetched.filters, Some(json!(filters)));
    assert_eq!(fetched.checks, Some(json!(checks)));
}

/// Seeds permissions across two resources and two roles so each of
/// `kernel::db::PermissionsFilter`'s four hand-written SQL branches — each with a
/// different `ORDER BY` — returns a genuinely different subset. The
/// `(resource_id, role)` and `(resource_id, None)` branches never order by
/// `resource_id`, so they're scoped to this step's own resource ids and
/// asserted exactly; the other two branches (`(None, Some(role))` and
/// `(None, None)`) aren't scoped to a resource at all, so — now that this
/// runs chained alongside other steps in the same database — their results
/// are narrowed to just the ids this step seeded (`subset_ids`) before the
/// ordering is checked, so permissions left behind by earlier steps don't
/// break the assertion.
async fn step_list_covers_all_four_permissionsfilter_branches_with_distinct_subsets(
    harness: &DbHarness,
) {
    step("list_covers_all_four_permissionsfilter_branches_with_distinct_subsets");

    let permissions = harness.permissions();

    let r1 = seed_resource(harness, "posts_list_r1").await;
    let r2 = seed_resource(harness, "comments_list_r2").await;

    let r1_admin_create = permissions
        .create(create_permission_input(r1.id, "admin", "create"))
        .await
        .expect("create r1/admin/create");
    let r1_admin_read = permissions
        .create(create_permission_input(r1.id, "admin", "read"))
        .await
        .expect("create r1/admin/read");
    let r1_editor_read = permissions
        .create(create_permission_input(r1.id, "editor", "read"))
        .await
        .expect("create r1/editor/read");
    let r2_admin_read = permissions
        .create(create_permission_input(r2.id, "admin", "read"))
        .await
        .expect("create r2/admin/read");
    let r2_editor_create = permissions
        .create(create_permission_input(r2.id, "editor", "create"))
        .await
        .expect("create r2/editor/create");

    // (Some(resource_id), Some(role)): ORDER BY p.action. Scoped to r1, so
    // immune to other steps' permissions regardless of their role/action.
    let by_resource_and_role = permissions
        .list(PermissionsFilter {
            resource_id: Some(r1.id),
            role: Some("admin".to_owned()),
        })
        .await
        .expect("list by resource and role");
    assert_eq!(
        ids(&by_resource_and_role),
        vec![r1_admin_create.id, r1_admin_read.id],
        "ordered by action: create before read"
    );

    // (Some(resource_id), None): ORDER BY p.role, p.action. Also scoped to r1.
    let by_resource_only = permissions
        .list(PermissionsFilter {
            resource_id: Some(r1.id),
            role: None,
        })
        .await
        .expect("list by resource only");
    assert_eq!(
        ids(&by_resource_only),
        vec![r1_admin_create.id, r1_admin_read.id, r1_editor_read.id],
        "ordered by role then action: admin/* before editor/*"
    );

    // (None, Some(role)): ORDER BY p.resource_id, p.action. Unscoped, so
    // narrow to this step's own ids before comparing.
    let by_role_only = permissions
        .list(PermissionsFilter {
            resource_id: None,
            role: Some("admin".to_owned()),
        })
        .await
        .expect("list by role only");
    let mut expected_by_role = [
        r1_admin_create.clone(),
        r1_admin_read.clone(),
        r2_admin_read.clone(),
    ];
    expected_by_role.sort_by(|a, b| {
        a.resource_id
            .cmp(&b.resource_id)
            .then(a.action.cmp(&b.action))
    });
    let expected_by_role_ids: Vec<Uuid> = expected_by_role.iter().map(|r| r.id).collect();
    assert_eq!(
        subset_ids(&by_role_only, &expected_by_role_ids),
        expected_by_role_ids,
        "ordered by resource_id then action"
    );

    // (None, None): ORDER BY p.resource_id, p.role, p.action. Also unscoped.
    let all = permissions
        .list(PermissionsFilter::default())
        .await
        .expect("list all");
    let mut expected_all = [
        r1_admin_create.clone(),
        r1_admin_read.clone(),
        r1_editor_read.clone(),
        r2_admin_read.clone(),
        r2_editor_create.clone(),
    ];
    expected_all.sort_by(|a, b| {
        a.resource_id
            .cmp(&b.resource_id)
            .then(a.role.cmp(&b.role))
            .then(a.action.cmp(&b.action))
    });
    let expected_all_ids: Vec<Uuid> = expected_all.iter().map(|r| r.id).collect();
    assert_eq!(
        subset_ids(&all, &expected_all_ids),
        expected_all_ids,
        "ordered by resource_id, then role, then action"
    );

    // Sanity: each filter really does carve out a different subset — the
    // point of seeding across two resources and two roles in the first
    // place.
    assert_eq!(by_resource_and_role.len(), 2);
    assert_eq!(by_resource_only.len(), 3);
    assert_eq!(expected_by_role_ids.len(), 3);
    assert_eq!(expected_all_ids.len(), 5);
}

async fn step_duplicate_resource_role_action_is_a_unique_violation(harness: &DbHarness) {
    step("duplicate_resource_role_action_is_a_unique_violation");

    let resource = seed_resource(harness, "posts_dup").await;
    let permissions = harness.permissions();

    permissions
        .create(create_permission_input(resource.id, "editor", "read"))
        .await
        .expect("first create succeeds");

    let err = permissions
        .create(create_permission_input(resource.id, "editor", "read"))
        .await
        .expect_err("duplicate (resource_id, role, action) must be rejected");

    match err {
        kernel::registry::RegistryError::Database(kernel::db::Error::UniqueViolation {
            constraint,
            ..
        }) => {
            // Observed by actually running this test against Postgres 17 —
            // this is the default `UNIQUE (resource_id, role, action)`
            // constraint name Postgres generates for the `permissions` table.
            assert_eq!(
                constraint.as_deref(),
                Some("metadata_permissions_resource_id_role_action_key"),
                "Postgres' generated constraint name for the compound unique key"
            );
        }
        other @ (kernel::registry::RegistryError::NotFound
        | kernel::registry::RegistryError::Bound { .. }
        | kernel::registry::RegistryError::Validation(_)
        | kernel::registry::RegistryError::Database(_)
        | kernel::registry::RegistryError::Json(_)) => {
            panic!("expected a unique-violation database error, got: {other:?}")
        }
    }
}

async fn step_patch_clear_on_filters_reaches_null_in_the_database(harness: &DbHarness) {
    step("patch_clear_on_filters_reaches_null_in_the_database");

    let resource = seed_resource(harness, "posts_patch_clear").await;
    let permissions = harness.permissions();

    let created = permissions
        .create(CreatePermissionInput {
            resource_id: resource.id,
            role: "editor".to_owned(),
            action: "read".to_owned(),
            fields: vec!["title".to_owned()],
            filters: Some(vec![
                json!({ "field": "owner_id", "operator": "eq", "claim": "id" }),
            ]),
            checks: None,
        })
        .await
        .expect("create permission with filters");
    assert!(created.filters.is_some(), "sanity: filters set on create");

    let updated = permissions
        .update(
            created.id,
            UpdatePermissionInput {
                filters: Patch::Clear,
                ..Default::default()
            },
        )
        .await
        .expect("update permission")
        .expect("permission exists");

    assert_eq!(
        updated.filters, None,
        "Patch::Clear must reach NULL in the database, not just the in-memory Patch"
    );
}

async fn step_patch_set_on_checks_writes_the_value(harness: &DbHarness) {
    step("patch_set_on_checks_writes_the_value");

    let resource = seed_resource(harness, "posts_patch_set").await;
    let permissions = harness.permissions();

    let created = permissions
        .create(create_permission_input(resource.id, "editor", "read"))
        .await
        .expect("create permission without checks");
    assert_eq!(created.checks, None, "sanity: no checks on create");

    let checks = vec![json!({ "field": "status", "operator": "eq", "value": "draft" })];
    let updated = permissions
        .update(
            created.id,
            UpdatePermissionInput {
                checks: Patch::Set(checks.clone()),
                ..Default::default()
            },
        )
        .await
        .expect("update permission")
        .expect("permission exists");

    assert_eq!(updated.checks, Some(json!(checks)));
}

async fn step_patch_unchanged_on_filters_leaves_it_intact_while_updating_role(harness: &DbHarness) {
    step("patch_unchanged_on_filters_leaves_it_intact_while_updating_role");

    let resource = seed_resource(harness, "posts_patch_unchanged").await;
    let permissions = harness.permissions();

    let filters = vec![json!({ "field": "owner_id", "operator": "eq", "claim": "id" })];
    let created = permissions
        .create(CreatePermissionInput {
            resource_id: resource.id,
            role: "editor".to_owned(),
            action: "read".to_owned(),
            fields: vec!["title".to_owned()],
            filters: Some(filters.clone()),
            checks: None,
        })
        .await
        .expect("create permission with filters");

    let updated = permissions
        .update(
            created.id,
            UpdatePermissionInput {
                role: Some("viewer".to_owned()),
                filters: Patch::Unchanged,
                ..Default::default()
            },
        )
        .await
        .expect("update permission")
        .expect("permission exists");

    assert_eq!(
        updated.role, "viewer",
        "the attribute actually targeted by this update must change"
    );
    assert_eq!(
        updated.filters,
        Some(json!(filters)),
        "Patch::Unchanged must leave an existing value intact"
    );
}

async fn step_delete_returns_true_then_false_for_the_same_id(harness: &DbHarness) {
    step("delete_returns_true_then_false_for_the_same_id");

    let resource = seed_resource(harness, "posts_delete_twice").await;
    let permissions = harness.permissions();

    let created = permissions
        .create(create_permission_input(resource.id, "editor", "read"))
        .await
        .expect("create permission");

    assert!(
        permissions
            .delete(created.id)
            .await
            .expect("first delete succeeds"),
        "first delete finds and removes the row"
    );
    assert!(
        !permissions
            .delete(created.id)
            .await
            .expect("second delete succeeds"),
        "second delete finds nothing left to remove"
    );
}

async fn step_delete_of_a_never_created_id_returns_false(harness: &DbHarness) {
    step("delete_of_a_never_created_id_returns_false");

    let permissions = harness.permissions();

    let deleted = permissions
        .delete(Uuid::new_v4())
        .await
        .expect("delete never-created id succeeds");
    assert!(!deleted);
}

#[tokio::test]
async fn permissions_repository_contract() {
    let harness = fresh_db().await;

    step_create_then_get_round_trips_fields_filters_and_checks(&harness).await;
    step_list_covers_all_four_permissionsfilter_branches_with_distinct_subsets(&harness).await;
    step_duplicate_resource_role_action_is_a_unique_violation(&harness).await;
    step_patch_clear_on_filters_reaches_null_in_the_database(&harness).await;
    step_patch_set_on_checks_writes_the_value(&harness).await;
    step_patch_unchanged_on_filters_leaves_it_intact_while_updating_role(&harness).await;
    step_delete_returns_true_then_false_for_the_same_id(&harness).await;
    step_delete_of_a_never_created_id_returns_false(&harness).await;
}
