//! End-to-end SQLite dual-backend coverage: migrate → registry/DDL → seed →
//! complete list/count/sort/filter query (Database port) and the same path
//! over HTTP (`charter serve`/`dev` wiring without Docker).
//!
//! Not a rewrite of the Postgres `TestApp` suite — focused on proving SQLite
//! has everything a complete query needs.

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

use chrono::Utc;
use integration_tests::{
    TestApp, assert_json_api_error, create_property_with, raw_sqlite, signup_homes_roles, step,
    unique_email,
};
use kernel::db::{
    CreateResource, Database, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery,
    DbSort, EnqueueJob, FieldKind, JobStore, Pool, Record, Resources, SqliteJobs, schema_manager,
};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn migrate_schema_crud_queue_and_complete_query() {
    let pool = raw_sqlite().await;
    assert_eq!(pool.dialect(), kernel::db::Dialect::Sqlite);

    let db: Arc<dyn Database> = kernel::db::database_for_pool(&pool, otel::noop());
    create_widgets_table(&pool, &db).await;
    let (alpha, gamma) = seed_widgets(&db).await;
    assert_filter_sort_count(&db, alpha.id, gamma.id).await;
    assert_scoped_update_and_soft_delete(&db, alpha.id).await;
    assert_queue_claim(&pool).await;
}

async fn create_widgets_table(pool: &Pool, db: &Arc<dyn Database>) {
    let manager = schema_manager(pool);
    // Registry create also runs dialect-aware DDL inside the transaction.
    Resources::new(Arc::clone(db))
        .create(CreateResource {
            name: "widgets".into(),
            enabled: Some(true),
            ..Default::default()
        })
        .await
        .expect("create resource + data table");
    assert!(manager.table_exists("widgets").await.expect("exists"));
    assert!(
        manager
            .table_is_current("widgets")
            .await
            .expect("is_current")
    );
}

async fn seed_widgets(db: &Arc<dyn Database>) -> (Record, Record) {
    let alpha = db
        .insert(
            "widgets",
            &json!({
                "name": "alpha",
                "n": 10,
                "active": true,
                "when": "2024-06-01T00:00:00Z",
                "note": "Hello Main St"
            }),
        )
        .await
        .expect("insert alpha");
    let _beta = db
        .insert(
            "widgets",
            &json!({
                "name": "beta",
                "n": 5,
                "active": false,
                "when": "2023-01-01T00:00:00Z",
                "note": "side street"
            }),
        )
        .await
        .expect("insert beta");
    let gamma = db
        .insert(
            "widgets",
            &json!({
                "name": "gamma",
                "n": 20,
                "active": true,
                "when": "2025-01-01T00:00:00Z",
                "note": "Main Avenue"
            }),
        )
        .await
        .expect("insert gamma");
    (alpha, gamma)
}

async fn assert_filter_sort_count(db: &Arc<dyn Database>, alpha_id: Uuid, gamma_id: Uuid) {
    let listed = db
        .list(
            "widgets",
            &DbListQuery {
                filters: vec![DbFilter {
                    field: "name".into(),
                    kind: FieldKind::Text,
                    op: DbFilterOp::Eq,
                    value: DbFilterValue::Text("alpha".into()),
                }],
                ..Default::default()
            },
        )
        .await
        .expect("eq list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, alpha_id);

    let expensive = db
        .list(
            "widgets",
            &DbListQuery {
                filters: vec![DbFilter {
                    field: "n".into(),
                    kind: FieldKind::Number,
                    op: DbFilterOp::Gte,
                    value: DbFilterValue::Number(10.0),
                }],
                sort: Some(DbSort {
                    field: "n".into(),
                    kind: FieldKind::Number,
                    direction: DbDirection::Asc,
                }),
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("gte list");
    assert_eq!(expensive.len(), 2);
    assert_eq!(expensive[0].id, alpha_id);
    assert_eq!(expensive[1].id, gamma_id);

    let total = db
        .count(
            "widgets",
            Some(&DbListQuery {
                filters: vec![DbFilter {
                    field: "n".into(),
                    kind: FieldKind::Number,
                    op: DbFilterOp::Gte,
                    value: DbFilterValue::Number(10.0),
                }],
                ..Default::default()
            }),
        )
        .await
        .expect("count");
    assert_eq!(total, 2);

    let filtered = db
        .list(
            "widgets",
            &DbListQuery {
                filters: vec![
                    DbFilter {
                        field: "active".into(),
                        kind: FieldKind::Boolean,
                        op: DbFilterOp::Eq,
                        value: DbFilterValue::Bool(true),
                    },
                    DbFilter {
                        field: "name".into(),
                        kind: FieldKind::Text,
                        op: DbFilterOp::In,
                        value: DbFilterValue::List(vec!["alpha".into(), "gamma".into()]),
                    },
                    DbFilter {
                        field: "note".into(),
                        kind: FieldKind::Text,
                        op: DbFilterOp::Contains,
                        value: DbFilterValue::Text("%main%".into()),
                    },
                    DbFilter {
                        field: "when".into(),
                        kind: FieldKind::Timestamp,
                        op: DbFilterOp::Gte,
                        value: DbFilterValue::Text("2024-01-01T00:00:00Z".into()),
                    },
                ],
                sort: Some(DbSort {
                    field: "name".into(),
                    kind: FieldKind::Text,
                    direction: DbDirection::Asc,
                }),
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect("combined filters");
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].data["name"], "alpha");
    assert_eq!(filtered[1].data["name"], "gamma");
}

async fn assert_scoped_update_and_soft_delete(db: &Arc<dyn Database>, alpha_id: Uuid) {
    let scope = [DbFilter {
        field: "active".into(),
        kind: FieldKind::Boolean,
        op: DbFilterOp::Eq,
        value: DbFilterValue::Bool(true),
    }];
    assert!(
        db.get("widgets", alpha_id, &scope)
            .await
            .expect("scoped get")
            .is_some()
    );
    assert!(
        db.scope_admits(&json!({ "active": true, "n": 1 }), &scope)
            .await
            .expect("admits")
    );
    assert!(
        !db.scope_admits(&json!({ "active": false, "n": 1 }), &scope)
            .await
            .expect("rejects")
    );

    let updated = db
        .update(
            "widgets",
            alpha_id,
            &json!({
                "name": "alpha",
                "n": 11,
                "active": true,
                "when": "2024-06-01T00:00:00Z",
                "note": "Hello Main St"
            }),
            &[],
        )
        .await
        .expect("update")
        .expect("row");
    assert_eq!(updated.data["n"], 11);

    let beta_row = db
        .list(
            "widgets",
            &DbListQuery {
                filters: vec![DbFilter {
                    field: "name".into(),
                    kind: FieldKind::Text,
                    op: DbFilterOp::Eq,
                    value: DbFilterValue::Text("beta".into()),
                }],
                ..Default::default()
            },
        )
        .await
        .expect("find beta");
    assert_eq!(beta_row.len(), 1);
    assert!(
        db.delete("widgets", beta_row[0].id, &[])
            .await
            .expect("delete")
    );
    assert_eq!(db.count("widgets", None).await.expect("live count"), 2);
}

async fn assert_queue_claim(pool: &Pool) {
    let sqlite = pool.as_sqlite().expect("sqlite pool").clone();
    let jobs = SqliteJobs::new(sqlite);
    let job_id = jobs
        .enqueue(EnqueueJob {
            queue: "default".into(),
            job_type: "smoke".into(),
            payload: json!({ "ok": true }),
            max_attempts: 3,
            available_at: Utc::now(),
            batch_id: None,
        })
        .await
        .expect("enqueue");
    let claimed = JobStore::claim(&jobs, 30.0, "worker-smoke", &["default".into()])
        .await
        .expect("claim")
        .expect("job claimed");
    assert_eq!(claimed.id, job_id);
    assert!(
        JobStore::claim(&jobs, 30.0, "worker-smoke-2", &["default".into()])
            .await
            .expect("second claim")
            .is_none()
    );
}

#[tokio::test]
async fn auth_signup_stack_on_sqlite() {
    let pool = raw_sqlite().await;
    let db = kernel::db::database_for_pool(&pool, otel::noop());
    let users = kernel::db::auth::Users::new(Arc::clone(&db));
    let accounts = kernel::db::auth::Accounts::new(Arc::clone(&db));
    let sessions = kernel::db::auth::Sessions::new(Arc::clone(&db));
    let keys = kernel::db::auth::ApiKeys::new(Arc::clone(&db));

    let user = users
        .create(kernel::db::auth::CreateUser {
            name: "Ada".into(),
            email: "ada@example.test".into(),
            email_verified: Some(false),
            role: Some("user".into()),
            ..Default::default()
        })
        .await
        .expect("create user");

    assert!(
        users
            .find_by_email("ada@example.test")
            .await
            .expect("find")
            .is_some()
    );

    accounts
        .create(kernel::db::auth::CreateAccount {
            user_id: user.id,
            account_id: user.id.to_string(),
            provider_id: "credential".into(),
            password: Some("hash".into()),
            access_token: None,
            refresh_token: None,
            id_token: None,
            access_token_expires_at: None,
            refresh_token_expires_at: None,
            scope: None,
        })
        .await
        .expect("create account");

    sessions
        .create(kernel::db::auth::CreateSession {
            user_id: user.id,
            token: "tok".into(),
            expires_at: Utc::now() + chrono::Duration::hours(1),
            ip_address: None,
            user_agent: None,
        })
        .await
        .expect("create session");

    keys.create(kernel::db::auth::CreateApiKey {
        user_id: user.id,
        name: Some("Initial key".into()),
        token_prefix: "chk_".into(),
        token_hash: "hash".into(),
        expires_at: None,
    })
    .await
    .expect("create api key");
}

#[tokio::test]
async fn import_homes_registry_loads_resource_graph_on_sqlite() {
    let pool = raw_sqlite().await;
    let cfg =
        kernel::registry_config::from_path(integration_tests::homes_yaml_path()).expect("parse");
    kernel::registry_config::Store::new(pool.clone())
        .import(&cfg)
        .await
        .expect("import");

    let loaded = Resources::new(kernel::db::database_for_pool(&pool, otel::noop()))
        .find("properties")
        .await
        .expect("find")
        .expect("properties present");
    assert!(loaded.resource.enabled);
    assert!(
        loaded.fields.len() >= 10,
        "homes properties should bind many fields, got {}",
        loaded.fields.len()
    );
    assert!(
        !loaded.permissions.is_empty(),
        "homes properties should have permissions"
    );
}

#[tokio::test]
async fn http_homes_registry_list_filter_sort_on_sqlite() {
    step("sqlite_http_homes_registry_complete_query");
    let app = TestApp::spawn_sqlite_with_homes_registry().await;
    let roles = signup_homes_roles(&app).await;

    let id = create_property_with(
        &app,
        &roles,
        json!({
            "title": "SQLite Query House",
            "price": 800_000,
            "status": "active",
            "address": "100 Main Street",
            "city": "Austin",
        }),
    )
    .await;

    // Unauthenticated is refused (homes YAML has no allowAnonymousAccess).
    let anon = roles
        .public
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("anon list");
    assert_eq!(anon.status(), 401);

    // Full list query: filter + sort + limit — the production query-string path.
    let response = roles
        .user
        .get(app.url("/v1/properties?price__gte=750000&status__eq=active&_sort=price&_limit=10"))
        .send()
        .await
        .expect("filtered list");
    assert_eq!(response.status(), 200, "user filtered list");
    let body: serde_json::Value = response.json().await.expect("list json");
    let rows = body["data"].as_array().expect("data array");
    assert!(
        rows.iter()
            .any(|row| row["id"].as_str() == Some(&id.to_string())),
        "seeded property should appear in filtered results: {body}"
    );

    let contains = roles
        .user
        .get(app.url("/v1/properties?address__contains=main&_sort=title"))
        .send()
        .await
        .expect("contains list");
    assert_eq!(contains.status(), 200);
    let contains_body: serde_json::Value = contains.json().await.expect("contains json");
    assert!(
        contains_body["data"]
            .as_array()
            .expect("data")
            .iter()
            .any(|row| row["id"].as_str() == Some(&id.to_string())),
        "contains filter should match Main Street: {contains_body}"
    );

    let show = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("show");
    assert_eq!(show.status(), 200);
    let shown: serde_json::Value = show.json().await.expect("show json");
    assert_eq!(
        shown["data"]["attributes"]["title"],
        json!("SQLite Query House")
    );
}

/// Spot-check: SQLite HTTP path applies claim owner filters the same way as
/// Postgres — a foreign id is 404 on show and delete, not 403.
#[tokio::test]
async fn http_owner_filter_hides_foreign_id_on_sqlite() {
    step("sqlite_http_owner_filter_hides_foreign_id");
    let app = TestApp::spawn_sqlite().await;

    let (client, owner_id) = app
        .signup_with_role(
            "Owner",
            &unique_email("sqlite-owner"),
            "correct-horse-battery-staple",
            Some("member"),
        )
        .await;

    let mine = app
        .register_owner_scoped_resource("owned_notes_sqlite", "member", "id", owner_id)
        .await;
    let foreign = app
        .seed_row(
            "owned_notes_sqlite",
            json!({ "owner_id": Uuid::new_v4().to_string() }),
        )
        .await;

    let list: serde_json::Value = client
        .get(app.url("/v1/owned_notes_sqlite"))
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("list json");
    let ids: Vec<String> = list["data"]
        .as_array()
        .expect("data")
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(ids, vec![mine.to_string()]);

    let show_mine = client
        .get(app.url(&format!("/v1/owned_notes_sqlite/{mine}")))
        .send()
        .await
        .expect("show mine");
    assert_eq!(show_mine.status(), 200);

    let show_foreign = client
        .get(app.url(&format!("/v1/owned_notes_sqlite/{foreign}")))
        .send()
        .await
        .expect("show foreign");
    assert_json_api_error(show_foreign, 404).await;

    let delete_foreign = client
        .delete(app.url(&format!("/v1/owned_notes_sqlite/{foreign}")))
        .send()
        .await
        .expect("delete foreign");
    assert_json_api_error(delete_foreign, 404).await;
}
