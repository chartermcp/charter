//! Pins the exact `registry::Permissions` sequence a forthcoming `charter
//! permissions` CLI will call into: `create`/`get`/`list`/`update`/`delete`
//! over `db::Permissions`. Unlike fields (`fields_provisioning.rs`),
//! permissions have zero physical footprint — no index, no DDL, nothing to
//! provision or drop — so this harness carries no `db::Manager` at all.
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

use db::{Database, PermissionsFilter, Pool, ResourceRow};
use integration_tests::raw_postgres;
use serde_json::json;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use types::{CreatePermissionInput, CreateResourceInput, Patch, UpdatePermissionInput};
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

    /// A fresh `registry::Permissions` handle, same cheap-clone rationale as
    /// `resources()`.
    fn permissions(&self) -> registry::Permissions {
        let db: Arc<dyn Database> = Arc::new(db::Postgres::new(self.pool.clone()));
        registry::Permissions::new(db)
    }
}

/// `raw_postgres` with no extra modules — the `resources`/`permissions`
/// tables are created unconditionally by `db::ensure_schema`, the same way
/// `fields_provisioning.rs` relies on it.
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

/// Permissions need a parent resource row to satisfy the `resource_id`
/// foreign key, but — unlike `fields_provisioning.rs`'s `seed_resource` —
/// nothing physical: no `ensure_table`, no `ensure_data_gin_index`.
/// Permissions never touch the data table.
async fn seed_resource(harness: &DbHarness, name: &str) -> ResourceRow {
    harness
        .resources()
        .create(create_resource_input(name))
        .await
        .expect("create resource metadata")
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

fn ids(rows: &[db::PermissionRow]) -> Vec<Uuid> {
    rows.iter().map(|r| r.id).collect()
}

#[tokio::test]
async fn create_then_get_round_trips_fields_filters_and_checks() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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
/// `db::PermissionsFilter`'s four hand-written SQL branches — each with a
/// different `ORDER BY` — returns a genuinely different subset. The
/// `(resource_id, role)` and `(resource_id, None)` branches never order by
/// `resource_id`, so their expected order is asserted exactly; the other two
/// branches sort primarily by `resource_id`, which Postgres assigns via
/// `gen_random_uuid()`, so the expected order there is computed from the
/// real ids (`Uuid`'s byte-wise `Ord` matches Postgres' uuid btree order)
/// rather than assumed.
#[tokio::test]
async fn list_covers_all_four_permissionsfilter_branches_with_distinct_subsets() {
    let harness = fresh_db().await;
    let permissions = harness.permissions();

    let r1 = seed_resource(&harness, "posts").await;
    let r2 = seed_resource(&harness, "comments").await;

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

    // (Some(resource_id), Some(role)): ORDER BY p.action.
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

    // (Some(resource_id), None): ORDER BY p.role, p.action.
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

    // (None, Some(role)): ORDER BY p.resource_id, p.action.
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
    assert_eq!(
        ids(&by_role_only),
        expected_by_role.iter().map(|r| r.id).collect::<Vec<_>>(),
        "ordered by resource_id then action"
    );

    // (None, None): ORDER BY p.resource_id, p.role, p.action.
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
    assert_eq!(
        ids(&all),
        expected_all.iter().map(|r| r.id).collect::<Vec<_>>(),
        "ordered by resource_id, then role, then action"
    );

    // Sanity: each filter really does carve out a different subset — the
    // point of seeding across two resources and two roles in the first
    // place.
    assert_eq!(by_resource_and_role.len(), 2);
    assert_eq!(by_resource_only.len(), 3);
    assert_eq!(by_role_only.len(), 3);
    assert_eq!(all.len(), 5);
}

#[tokio::test]
async fn duplicate_resource_role_action_is_a_unique_violation() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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
        registry::RegistryError::Database(db::Error::UniqueViolation { constraint, .. }) => {
            // Observed by actually running this test against Postgres 17 —
            // this is the default `UNIQUE (resource_id, role, action)`
            // constraint name Postgres generates for the `permissions` table.
            assert_eq!(
                constraint.as_deref(),
                Some("permissions_resource_id_role_action_key"),
                "Postgres' generated constraint name for the compound unique key"
            );
        }
        other @ (registry::RegistryError::NotFound
        | registry::RegistryError::Validation(_)
        | registry::RegistryError::Database(_)
        | registry::RegistryError::Json(_)) => {
            panic!("expected a unique-violation database error, got: {other:?}")
        }
    }
}

#[tokio::test]
async fn patch_clear_on_filters_reaches_null_in_the_database() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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

#[tokio::test]
async fn patch_set_on_checks_writes_the_value() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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

#[tokio::test]
async fn patch_unchanged_on_filters_leaves_it_intact_while_updating_role() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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

#[tokio::test]
async fn delete_returns_true_then_false_for_the_same_id() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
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

#[tokio::test]
async fn delete_of_a_never_created_id_returns_false() {
    let harness = fresh_db().await;
    let permissions = harness.permissions();

    let deleted = permissions
        .delete(Uuid::new_v4())
        .await
        .expect("delete never-created id succeeds");
    assert!(!deleted);
}

/// `registry::Permissions::create` validates `action` against
/// `HTTP_ACTIONS` (create/read/update/delete), deliberately excluding
/// `types::Action::Import`, which only `charter import` can produce —
/// `registry::Permissions::validate_shape` (used by `crates/config`) skips
/// this check for exactly that reason.
#[tokio::test]
async fn create_rejects_the_import_action_with_a_validation_error() {
    let harness = fresh_db().await;
    let resource = seed_resource(&harness, "posts").await;
    let permissions = harness.permissions();

    let err = permissions
        .create(CreatePermissionInput {
            resource_id: resource.id,
            role: "importer".to_owned(),
            action: "import".to_owned(),
            fields: vec!["title".to_owned()],
            filters: None,
            checks: None,
        })
        .await
        .expect_err("import is not in HTTP_ACTIONS");

    match err {
        registry::RegistryError::Validation(errors) => {
            assert!(
                errors
                    .errors
                    .iter()
                    .any(|e| e.field == "action" && e.code == "invalid_value"),
                "{:?}",
                errors.errors
            );
        }
        other @ (registry::RegistryError::NotFound
        | registry::RegistryError::Database(_)
        | registry::RegistryError::Json(_)) => {
            panic!("expected a validation error, got: {other:?}")
        }
    }
}
