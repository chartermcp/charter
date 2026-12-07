//! Integration coverage for write-scope pre-checks with system-column atoms.
//!
//! Create / replace / patch / import all call [`super::run_scope_admits`] (or
//! the batch form) before writing. These tests exercise that path with the
//! documented owner-or-member filter on `id` + `refTable`.

use serde_json::json;
use uuid::Uuid;

use super::postgres::{run_scope_admits, run_scope_rejects_any};
use crate::db::list_query::{DbColumn, DbFilter, DbFilterOp, DbFilterValue, DbRefTableSubquery, FieldKind};
use crate::db::{Database, Manager, Postgres};

fn owner_or_member_scope(caller: &str) -> Vec<DbFilter> {
    vec![DbFilter {
        field: "_or".to_owned(),
        kind: FieldKind::Text,
        op: DbFilterOp::Eq,
        value: DbFilterValue::None,
        column: None,
        relation: None,
        ref_table: None,
        or_group: Some(vec![
            DbFilter {
                field: "owner_id".to_owned(),
                kind: FieldKind::Text,
                op: DbFilterOp::Eq,
                value: DbFilterValue::Text(caller.to_owned()),
                column: None,
                relation: None,
                ref_table: None,
                or_group: None,
            },
            DbFilter {
                field: "id".to_owned(),
                kind: FieldKind::Text,
                op: DbFilterOp::In,
                value: DbFilterValue::Text(caller.to_owned()),
                column: Some(DbColumn::Id),
                relation: None,
                ref_table: Some(DbRefTableSubquery {
                    table: "memberships".to_owned(),
                    field: "list_id".to_owned(),
                    claim_field: "user_id".to_owned(),
                }),
                or_group: None,
            },
        ]),
    }]
}

async fn setup_lists_and_memberships(pool: &sqlx::PgPool) -> (Uuid, Uuid, Uuid) {
    let manager = Manager::new(pool.clone());
    manager.ensure_table("lists").await.expect("lists table");
    manager.ensure_table("memberships").await.expect("memberships table");

    let owner = Uuid::new_v4();
    let member = Uuid::new_v4();
    let db = Postgres::new(pool.clone());

    let list = Database::insert(
        &db,
        "lists",
        &json!({ "name": "Groceries", "owner_id": owner.to_string() }),
    )
    .await
    .expect("insert list");
    Database::insert(
        &db,
        "memberships",
        &json!({
            "list_id": list.id.to_string(),
            "user_id": member.to_string()
        }),
    )
    .await
    .expect("insert membership");

    (owner, member, list.id)
}

#[tokio::test]
async fn create_precheck_admits_owner_without_row_id() {
    let Some(url) = crate::db::testing::configured_database_url() else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let guard = crate::db::testing::connect_transactional(&url)
        .await
        .expect("test database");
    let pool = guard.pool();
    let (owner, _member, _list_id) = setup_lists_and_memberships(pool).await;

    // Create has no `id` yet. The membership arm projects NULL and fails
    // closed; the owner arm still admits.
    let candidate = json!({ "name": "Errands", "owner_id": owner.to_string() });
    let admitted = run_scope_admits(pool, &candidate, &owner_or_member_scope(&owner.to_string()))
        .await
        .expect("scope admits");
    assert!(admitted, "owner create must admit without a stamped id");
}

#[tokio::test]
async fn replace_precheck_admits_member_via_id_ref_table() {
    let Some(url) = crate::db::testing::configured_database_url() else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let guard = crate::db::testing::connect_transactional(&url)
        .await
        .expect("test database");
    let pool = guard.pool();
    let (_owner, member, list_id) = setup_lists_and_memberships(pool).await;

    // Replace stamps system columns onto the scope-check copy only.
    let candidate = json!({
        "name": "Groceries",
        "owner_id": Uuid::new_v4().to_string(),
        "id": list_id.to_string(),
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": "2024-01-01T00:00:00Z"
    });
    let admitted = run_scope_admits(pool, &candidate, &owner_or_member_scope(&member.to_string()))
        .await
        .expect("scope admits");
    assert!(admitted, "member replace must admit via id IN memberships");
}

#[tokio::test]
async fn patch_precheck_rejects_outsider_even_with_stamped_id() {
    let Some(url) = crate::db::testing::configured_database_url() else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let guard = crate::db::testing::connect_transactional(&url)
        .await
        .expect("test database");
    let pool = guard.pool();
    let (_owner, _member, list_id) = setup_lists_and_memberships(pool).await;
    let outsider = Uuid::new_v4();

    let candidate = json!({
        "name": "Groceries",
        "owner_id": Uuid::new_v4().to_string(),
        "id": list_id.to_string(),
        "created_at": "2024-01-01T00:00:00Z",
        "updated_at": "2024-01-01T00:00:00Z"
    });
    let admitted = run_scope_admits(pool, &candidate, &owner_or_member_scope(&outsider.to_string()))
        .await
        .expect("scope admits");
    assert!(!admitted, "outsider patch must not admit");
}

#[tokio::test]
async fn import_precheck_rejects_first_out_of_scope_row() {
    let Some(url) = crate::db::testing::configured_database_url() else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let guard = crate::db::testing::connect_transactional(&url)
        .await
        .expect("test database");
    let pool = guard.pool();
    let (owner, _member, _list_id) = setup_lists_and_memberships(pool).await;
    let outsider = Uuid::new_v4();

    // Import rows have no id (create-shaped). Owner admits; outsider rejects.
    let candidates = vec![
        json!({ "name": "A", "owner_id": owner.to_string() }),
        json!({ "name": "B", "owner_id": outsider.to_string() }),
    ];
    let rejected = run_scope_rejects_any(pool, &candidates, &owner_or_member_scope(&owner.to_string()))
        .await
        .expect("scope rejects any");
    assert_eq!(rejected, Some(1), "second import row is outside owner scope");
}

#[tokio::test]
async fn create_precheck_does_not_error_on_id_column_without_value() {
    let Some(url) = crate::db::testing::configured_database_url() else {
        eprintln!("skipping: TEST_DATABASE_URL not set");
        return;
    };
    let guard = crate::db::testing::connect_transactional(&url)
        .await
        .expect("test database");
    let pool = guard.pool();
    let (_owner, member, _list_id) = setup_lists_and_memberships(pool).await;

    // Member creating a list they do not own and that has no id yet: must
    // return false, not a missing-column SQL error.
    let candidate = json!({ "name": "Intruder", "owner_id": Uuid::new_v4().to_string() });
    let admitted = run_scope_admits(pool, &candidate, &owner_or_member_scope(&member.to_string()))
        .await
        .expect("scope admits must not SQL-error");
    assert!(!admitted);
}
