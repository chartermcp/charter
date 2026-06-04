//! End-to-end coverage for `POST /v1/{resource}/import`.
//!
//! Layout matches `homes_registry.rs`: spin up `TestApp`, import the homes
//! registry, create users for each role, then exercise the import endpoint
//! across `preview`, the happy `import` path (with a real worker draining
//! the dispatched batch), validation failure, role-permission denial, and
//! the "no JWT auto-injection" contract.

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
use std::path::PathBuf;
use std::time::{Duration, Instant};

use db::{
    Batches, CreatePermission, Permissions, PermissionsFilter, ResourceWithRelations, Resources,
};
use queue::Worker;
use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

fn cookie_client() -> reqwest::Client {
    reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("build reqwest client")
}

struct Roles {
    user: reqwest::Client,
    user_id: Uuid,
    agent: reqwest::Client,
    agent_id: Uuid,
}

async fn setup() -> (TestApp, Roles) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let user_client = cookie_client();
    let user_id = app
        .signup(
            &user_client,
            "Regular User",
            &format!("user-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;

    let agent_client = cookie_client();
    let agent_id = app
        .signup(
            &agent_client,
            "Agent Smith",
            &format!("agent-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(agent_id, "agent").await;

    (
        app,
        Roles {
            user: user_client,
            user_id,
            agent: agent_client,
            agent_id,
        },
    )
}

async fn load_resource(app: &TestApp, name: &str) -> ResourceWithRelations {
    Resources::new(app.pool.clone())
        .find(name)
        .await
        .expect("find resource")
        .expect("resource exists")
}

/// Mirror the `create` permission row onto a fresh `import` row for the same
/// role. The middleware maps `POST /v1/{r}/import` to `Action::Import`, so
/// permissions are looked up separately from `create` even when the field
/// list is identical.
///
/// Idempotent: the registry already seeds some `import` permissions (e.g.
/// `agent → properties` in `homes.yaml`), so this no-ops when one exists rather
/// than colliding on the `(resource_id, role, action)` unique key.
async fn add_import_permission(app: &TestApp, resource_name: &str, role: &str) {
    let permissions = Permissions::new(app.pool.clone());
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
async fn preview_reports_mapping_and_diagnostics() {
    let (app, roles) = setup().await;
    add_import_permission(&app, "properties", "agent").await;

    // CSV with one unknown header, one missing required column (zip_code),
    // and one type mismatch (bedrooms = "three").
    let csv = "title,price,bedrooms,bathrooms,property_type,status,address,city,state,extra_col\n\
               Sunny 3BR,750000,three,2,house,active,123 Main,Austin,TX,ignored\n\
               Cozy 2BR,400000,2,1,condo,active,456 Oak,Austin,TX,whatever\n";

    let response = roles
        .agent
        .post(app.url("/v1/properties/import"))
        .query(&[("action", "preview")])
        .body(csv.to_owned())
        .send()
        .await
        .expect("preview request");
    assert_eq!(response.status(), 200, "preview should be 200");
    let body: Value = response.json().await.expect("preview json");

    let attrs = &body["data"]["attributes"];
    assert_eq!(attrs["total_rows"], 2);

    assert!(
        attrs["unknown_headers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("extra_col")),
        "extra_col flagged as unknown"
    );
    assert!(
        attrs["missing_required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("zip_code")),
        "zip_code flagged as missing"
    );
    assert!(
        attrs["type_mismatches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["header"].as_str() == Some("bedrooms")),
        "bedrooms flagged as a type mismatch"
    );

    // A mapped column carries the full field metadata shape.
    let title_mapping = attrs["mapping"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["header"].as_str() == Some("title"))
        .expect("title column in mapping");
    assert_eq!(title_mapping["field"].as_str(), Some("title"));
    assert_eq!(title_mapping["field_type"].as_str(), Some("string"));
    assert_eq!(title_mapping["required"].as_bool(), Some(true));
    assert_eq!(title_mapping["sortable"].as_bool(), Some(true));
    assert_eq!(title_mapping["searchable"].as_bool(), Some(true));
    assert_eq!(title_mapping["unique"].as_bool(), Some(false));
    // Optional fields are null when unset (no display_name on `title` in homes.yaml).
    assert!(title_mapping["display_name"].is_null());

    // The handler stages NO rows for a preview.
    let (stage_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stage_count, 0, "preview must not stage rows");
}

#[tokio::test]
async fn import_dispatches_batch_and_worker_inserts_rows() {
    let (app, roles) = setup().await;
    add_import_permission(&app, "properties", "agent").await;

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

    // Staging tables populated.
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

    // Queue has 3 batched jobs.
    let (job_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM queue_jobs WHERE batch_id = $1")
            .bind(batch_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(job_count, 3);

    // Start a worker, drain the batch, then assert the property rows landed.
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = app.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(2)
            .queues(vec!["imports".to_owned(), "default".to_owned()])
            .register::<csv_import::ImportBatchJob>()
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
async fn validation_failure_returns_422_with_row_pointers() {
    let (app, roles) = setup().await;
    add_import_permission(&app, "properties", "agent").await;

    // CSV missing zip_code entirely and with a bad property_type on row 1.
    let csv = "title,price,bedrooms,bathrooms,property_type,status,address,city,state\n\
               Sunny 3BR,750000,3,2,castle,active,123 Main,Austin,TX\n\
               Cozy 2BR,400000,2,1,condo,active,456 Oak,Austin,TX\n";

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

    // Nothing was staged.
    let (stage_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM csv_imports")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stage_count, 0);
    let (job_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_jobs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(job_count, 0);
}

#[tokio::test]
async fn forbidden_without_import_permission() {
    let (app, roles) = setup().await;
    // `user` has `create` on favorites (from homes.yaml) but NOT `import` —
    // unlike `agent → properties`, the registry does not seed favorites/import,
    // so we deliberately skip `add_import_permission` here. The request must be
    // denied at the permission layer.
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

#[tokio::test]
async fn no_jwt_auto_injection_for_user_id() {
    let (app, roles) = setup().await;
    // The live POST handler for `favorites` would inject `user_id` from the
    // JWT claim. Import must NOT — the CSV has to carry it explicitly.
    add_import_permission(&app, "favorites", "user").await;

    // Pre-create one property the user can favorite.
    let prop_id = create_property(&app, &roles).await;

    // CSV omits user_id entirely.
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

    // And the same CSV WITH user_id should succeed.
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
