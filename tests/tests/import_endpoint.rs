//! End-to-end coverage for `POST /v1/{resource}/import`: the happy `import`
//! path (with a real worker draining the dispatched batch), validation
//! failure, role-permission denial, and the "no JWT auto-injection" contract.
//!
//! `?action=preview`'s diagnostics/mapping logic is unit-tested directly in
//! `crates/csv_import/src/preview.rs`; the test here only pins the handler's
//! wire-JSON formatting step (`preview_response` in
//! `crates/server/src/handlers/records.rs`) and the no-staging invariant.
//!
//! Two scenarios share this file's fixtures. The worker-draining scenario
//! (`import_dispatches_batch_and_worker_inserts_rows`) stays alone in its own
//! `#[tokio::test]`: it runs a real queue `Worker` behind a 30s
//! `wait_for_batch_finish` poll, and its unscoped `_properties`/
//! `csv_import_rows` counts only hold on a pristine DB. The remaining four
//! tests are cheap and don't touch those tables in a way that collides, so
//! they're chained onto one Postgres container as ordered steps.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use db::{
    Batches, CreatePermission, Permissions, PermissionsFilter, ResourceWithRelations, Resources,
};
use integration_tests::{TestApp, step, unique_email};
use queue::Worker;
use serde_json::{Value, json};
use uuid::Uuid;

struct Roles {
    user: reqwest::Client,
    user_id: Uuid,
    agent: reqwest::Client,
    agent_id: Uuid,
}

async fn setup() -> (TestApp, Roles) {
    let app = TestApp::spawn_with_homes_registry().await;

    let (user, user_id) = app
        .signup_with_role(
            "Regular User",
            &unique_email("user"),
            "correct-horse-battery-staple",
            None,
        )
        .await;

    let (agent, agent_id) = app
        .signup_with_role(
            "Agent Smith",
            &unique_email("agent"),
            "correct-horse-battery-staple",
            Some("agent"),
        )
        .await;

    (
        app,
        Roles {
            user,
            user_id,
            agent,
            agent_id,
        },
    )
}

async fn load_resource(app: &TestApp, name: &str) -> ResourceWithRelations {
    Resources::new(app.db())
        .find(name)
        .await
        .expect("find resource")
        .expect("resource exists")
}

/// Mirror the `create` permission row onto a fresh `import` row for the same
/// role — the middleware maps `POST /v1/{r}/import` to `Action::Import`, so
/// it's looked up separately from `create` even with an identical field list.
/// Idempotent: no-ops if the registry already seeded an `import` row (e.g.
/// `agent → properties`) rather than colliding on the unique key.
async fn add_import_permission(app: &TestApp, resource_name: &str, role: &str) {
    let permissions = Permissions::new(app.db());
    let resource = load_resource(app, resource_name).await;
    let mut existing = permissions
        .list(PermissionsFilter {
            resource_id: Some(resource.resource.id),
            role: Some(role.to_owned()),
        })
        .await
        .expect("list perms");
    if existing.iter().any(|p| p.action == "import") {
        return;
    }
    let create = existing
        .iter_mut()
        .find(|p| p.action == "create")
        .expect("create permission exists");

    permissions
        .create(CreatePermission {
            resource_id: resource.resource.id,
            role: role.to_owned(),
            action: "import".to_owned(),
            fields: create.fields.clone(),
            filters: create.filters.clone(),
            // Drop the `checks` (which often reference `claim: id`) since
            // import requires the CSV to carry every value explicitly.
            checks: None,
        })
        .await
        .expect("create import permission");
}

async fn wait_for_batch_finish(pool: &db::Pool, batch_id: Uuid, timeout: Duration) {
    let batches = Batches::new(pool.clone());
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(row) = batches.find(batch_id).await.expect("find batch") {
            if row.finished_at.is_some() {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "batch {batch_id} did not finish within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn import_batch_dispatch_and_worker_processing() {
    let (app, roles) = setup().await;
    step_import_dispatches_batch_and_worker_inserts_rows(&app, &roles).await;
}

async fn step_import_dispatches_batch_and_worker_inserts_rows(app: &TestApp, roles: &Roles) {
    step("import_dispatches_batch_and_worker_inserts_rows");
    add_import_permission(app, "properties", "agent").await;

    // 25 rows so the handler produces ceil(25/10) = 3 batched jobs.
    let mut csv = String::from(
        "title,price,bedrooms,bathrooms,property_type,status,address,city,state,zip_code\n",
    );
    for i in 0..25_u32 {
        let _ = writeln!(
            csv,
            "House {i},{},3,2,house,active,{i} Main St,Austin,TX,7870{}",
            500_000 + i * 1000,
            i % 10
        );
    }

    let response = roles
        .agent
        .post(app.url("/v1/properties/import"))
        .query(&[("action", "import")])
        .body(csv.clone())
        .send()
        .await
        .expect("import request");
    assert_eq!(response.status(), 202, "import should be 202 Accepted");
    let body: Value = response.json().await.expect("import json");

    let attrs = &body["data"]["attributes"];
    assert_eq!(attrs["total_rows"], 25);
    assert_eq!(attrs["batch_count"], 3);
    assert_eq!(attrs["rows_per_job"], 10);
    let batch_id: Uuid =
        Uuid::parse_str(attrs["batch_id"].as_str().unwrap()).expect("parse batch_id");

    let (stage_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stage_count, 1);
    let (row_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_import_rows")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(row_count, 25);

    let (job_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM queue_jobs WHERE batch_id = $1")
            .bind(batch_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(job_count, 3);

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = app.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(2)
            .queues(vec!["imports".to_owned(), "default".to_owned()])
            .register::<server::jobs::ImportBatchJob>()
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_for_batch_finish(&app.pool, batch_id, Duration::from_secs(30)).await;

    let (inserted,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM csv_import_rows WHERE status = 'inserted'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(inserted, 25, "every staged row should be inserted");

    // Resource tables are mounted under `safe_table_name("properties")` =
    // `_properties` so they never collide with system tables.
    let (props,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM _properties")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        props, 25,
        "every imported row should land in the properties table"
    );

    tx.send(()).unwrap();
    handle.await.unwrap();
}

#[tokio::test]
async fn import_validation_and_permission_denial() {
    let (app, roles) = setup().await;
    step_validation_failure_returns_422_with_row_pointers(&app, &roles).await;
    step_preview_returns_flattened_mapping_and_stages_nothing(&app, &roles).await;
    step_forbidden_without_import_permission(&app, &roles).await;
}

/// Split from `import_validation_and_permission_denial` rather than chained onto
/// it, because the two make contradictory demands on the same cached resource.
/// `forbidden_without_import_permission` requires `favorites` to have *no*
/// `import` permission and warms `resource_context`'s cache with that fact,
/// while this scenario grants one. The grant has to be a direct store write —
/// `import` is deliberately absent from `registry::rules::HTTP_ACTIONS`, so the
/// metadata API rejects it (see the unit test in `crates/registry/src/permissions.rs`)
/// — and direct writes never call `ResourceCache::invalidate_all`. Chained, the
/// grant stays invisible behind the warm cache until the 60s TTL expires.
#[tokio::test]
async fn import_requires_explicit_user_id_with_no_jwt_injection() {
    let (app, roles) = setup().await;
    step_no_jwt_auto_injection_for_user_id(&app, &roles).await;
}

async fn step_validation_failure_returns_422_with_row_pointers(app: &TestApp, roles: &Roles) {
    step("validation_failure_returns_422_with_row_pointers");
    add_import_permission(app, "properties", "agent").await;

    // CSV missing zip_code entirely and with a bad property_type on row 1.
    let csv = "title,price,bedrooms,bathrooms,property_type,status,address,city,state\n\
               Sunny 3BR,750000,3,2,castle,active,123 Main,Austin,TX\n\
               Cozy 2BR,400000,2,1,condo,active,456 Oak,Austin,TX\n";

    // Delta-form rather than absolute-zero: this scenario chains other steps
    // onto the same DB, so only "unchanged since before this request" is a
    // valid invariant, not "the tables are empty."
    let (stage_before,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (job_before,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_jobs")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = roles
        .agent
        .post(app.url("/v1/properties/import"))
        .query(&[("action", "import")])
        .body(csv.to_owned())
        .send()
        .await
        .expect("import request");
    assert_eq!(response.status(), 422, "validation failure should be 422");
    let body: Value = response.json().await.expect("error json");

    let errors = body["errors"].as_array().expect("errors array");
    let pointers: Vec<String> = errors
        .iter()
        .filter_map(|e| e["source"]["pointer"].as_str().map(str::to_owned))
        .collect();
    assert!(
        pointers.iter().any(|p| p.ends_with("/zip_code")),
        "missing zip_code pointer surfaced: {pointers:?}"
    );
    assert!(
        pointers.iter().any(|p| p == "/data/rows/0/property_type"),
        "row 0 property_type pointer surfaced: {pointers:?}"
    );

    let (stage_after,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        stage_after, stage_before,
        "nothing should be staged on validation failure"
    );
    let (job_after,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_jobs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(job_after, job_before);
}

async fn step_preview_returns_flattened_mapping_and_stages_nothing(app: &TestApp, roles: &Roles) {
    step("preview_returns_flattened_mapping_and_stages_nothing");
    add_import_permission(app, "properties", "agent").await;

    // `title`/`price` map to real fields; `unknown_col` doesn't. None of the
    // other required fields (bedrooms, property_type, address, ...) are
    // present, so they should surface in `missing_required`.
    let csv = "title,price,unknown_col\nNice Home,500000,foo\n";

    // Delta-form: see the comment in the validation-failure step above.
    let (stage_before,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = roles
        .agent
        .post(app.url("/v1/properties/import"))
        .query(&[("action", "preview")])
        .body(csv.to_owned())
        .send()
        .await
        .expect("preview request");
    assert_eq!(response.status(), 200, "preview should be 200 OK");
    let body: Value = response.json().await.expect("preview json");

    let attrs = &body["data"]["attributes"];
    let mapping = attrs["mapping"].as_array().expect("mapping array");
    let title_mapping = mapping
        .iter()
        .find(|m| m["header"].as_str() == Some("title"))
        .expect("title header present in mapping");
    assert_eq!(title_mapping["field"], "title");
    assert_eq!(title_mapping["field_type"], "string");
    assert_eq!(title_mapping["required"], true);
    assert_eq!(title_mapping["sortable"], true);
    assert_eq!(title_mapping["searchable"], true);
    assert_eq!(title_mapping["unique"], false);
    assert!(title_mapping["display_name"].is_null());
    assert!(title_mapping["description"].is_null());
    assert!(title_mapping["content_type"].is_null());

    let price_mapping = mapping
        .iter()
        .find(|m| m["header"].as_str() == Some("price"))
        .expect("price header present in mapping");
    assert_eq!(price_mapping["content_type"], "currency");

    let unknown_headers = attrs["unknown_headers"]
        .as_array()
        .expect("unknown_headers array");
    assert!(
        unknown_headers
            .iter()
            .any(|h| h.as_str() == Some("unknown_col")),
        "unknown_col surfaced as an unknown header: {unknown_headers:?}"
    );
    let missing_required = attrs["missing_required"]
        .as_array()
        .expect("missing_required array");
    assert!(
        missing_required
            .iter()
            .any(|f| f.as_str() == Some("bedrooms")),
        "bedrooms surfaced as missing_required: {missing_required:?}"
    );
    assert!(attrs["type_mismatches"].as_array().is_some());

    let (stage_after,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stage_after, stage_before, "preview must not stage rows");
}

async fn step_forbidden_without_import_permission(app: &TestApp, roles: &Roles) {
    step("forbidden_without_import_permission");
    // Unlike `agent → properties`, homes.yaml doesn't seed favorites/import,
    // so `add_import_permission` is deliberately skipped: `user` only has
    // `create` on favorites, not `import`.
    let csv = "property_id,user_id\n\
               00000000-0000-0000-0000-000000000001,00000000-0000-0000-0000-000000000002\n";

    let response = roles
        .user
        .post(app.url("/v1/favorites/import"))
        .query(&[("action", "import")])
        .body(csv.to_owned())
        .send()
        .await
        .expect("import request");
    assert_eq!(
        response.status(),
        403,
        "user has `create` but not `import` on favorites; expect 403"
    );

    let body: Value = response.json().await.expect("error json");
    let detail = body["errors"][0]["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("import"),
        "error detail mentions the missing `import` action: `{detail}`"
    );
}

async fn step_no_jwt_auto_injection_for_user_id(app: &TestApp, roles: &Roles) {
    step("no_jwt_auto_injection_for_user_id");
    // The live POST handler for `favorites` would inject `user_id` from the
    // JWT claim. Import must NOT — the CSV has to carry it explicitly.
    add_import_permission(app, "favorites", "user").await;

    let prop_id = create_property(app, roles).await;
    let csv = format!("property_id\n{prop_id}\n");

    let response = roles
        .user
        .post(app.url("/v1/favorites/import"))
        .query(&[("action", "import")])
        .body(csv.clone())
        .send()
        .await
        .expect("import request");
    assert_eq!(
        response.status(),
        422,
        "user_id must be present in the CSV (no JWT auto-injection)"
    );

    let body: Value = response.json().await.expect("error json");
    let errors = body["errors"].as_array().expect("errors array");
    assert!(
        errors
            .iter()
            .any(|e| e["source"]["pointer"].as_str() == Some("/data/rows/0/user_id")),
        "user_id is reported as required at /data/rows/0/user_id; errors: {errors:?}"
    );

    let csv_ok = format!("property_id,user_id\n{prop_id},{}\n", roles.user_id);
    let response = roles
        .user
        .post(app.url("/v1/favorites/import"))
        .query(&[("action", "import")])
        .body(csv_ok)
        .send()
        .await
        .expect("import request");
    assert_eq!(
        response.status(),
        202,
        "with user_id present, the import should be accepted"
    );
}

/// Create one property as agent and return its id; used by the favorites
/// test so the foreign-key constraint on `property_id` is satisfied.
async fn create_property(app: &TestApp, roles: &Roles) -> Uuid {
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "For Favorites Test",
                    "price": 100_000,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1 Test St",
                    "city": "Austin",
                    "state": "TX",
                    "zip_code": "78701",
                    "listed_by": roles.agent_id.to_string(),
                }
            }
        }))
        .send()
        .await
        .expect("create property");
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("create json");
    Uuid::parse_str(body["data"]["id"].as_str().unwrap()).expect("property id")
}
