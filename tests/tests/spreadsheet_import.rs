//! End-to-end coverage for the library half of `charter import excel|csv`: the
//! inferred config creates the resource, its fields, and its data table, and
//! the rows staged against those fields land in the table once a worker drains
//! the queue.
//!
//! The CLI has no process-level harness, so this drives the same crates the
//! `import` subcommands do — `kernel::registry_config::Store`, `csv_import`, `kernel::db::CsvImports`,
//! and `server::jobs::ImportBatchJob` — against a real Postgres.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::time::{Duration, Instant};

use csv_import::{ParsedCsv, validate_rows};
use integration_tests::{TestApp, step};
use kernel::db::{
    Batches, CreateCsvImport, CreateCsvImportRow, CsvImportRows, CsvImports, Resources,
};
use kernel::jobs::{QueueExt, Worker};
use serde_json::{Value, json};
use server::jobs::{ImportBatchJob, ROWS_PER_JOB};
use uuid::Uuid;

/// The config `import excel` infers from a sheet whose columns are
/// `Name` (string), `Score` (float), and `Active` (boolean).
fn inferred_config() -> kernel::registry_config::Config {
    let field = |name: &str, ty: kernel::registry_config::FieldType, display: Option<&str>| {
        kernel::registry_config::Field {
            name: name.to_owned(),
            ty,
            display_name: display.map(str::to_owned),
            description: None,
            content_type: None,
            enum_values: Vec::new(),
            relations: None,
        }
    };
    let binding = |name: &str| kernel::registry_config::FieldBinding {
        field: name.to_owned(),
        required: false,
        sortable: false,
        searchable: false,
        unique: false,
        default_value: Value::Null,
        validations: Vec::new(),
        generated_from: None,
    };

    kernel::registry_config::Config {
        resources: vec![kernel::registry_config::Resource {
            name: "people".to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            fields: vec![binding("name"), binding("score"), binding("active")],
        }],
        fields: vec![
            field(
                "name",
                kernel::registry_config::FieldType::String,
                Some("Name"),
            ),
            field(
                "score",
                kernel::registry_config::FieldType::Number,
                Some("Score"),
            ),
            field(
                "active",
                kernel::registry_config::FieldType::Boolean,
                Some("Active"),
            ),
        ],
        permissions: Vec::new(),
        webhooks: Vec::new(),
    }
}

/// The sheet's rows, headed by the field names the columns map to — what
/// `Inferred::rows` builds out of the spreadsheet reader's `read_sheet`.
fn parsed_rows(count: usize) -> ParsedCsv {
    ParsedCsv {
        headers: vec!["name".to_owned(), "score".to_owned(), "active".to_owned()],
        rows: (0..count)
            .map(|i| {
                vec![
                    format!("Person {i}"),
                    format!("{}.5", i),
                    if i % 2 == 0 { "true" } else { "false" }.to_owned(),
                ]
            })
            .collect(),
    }
}

async fn wait_for_batch_finish(pool: &kernel::db::Pool, batch_id: Uuid, timeout: Duration) {
    let batches = Batches::new(pool.as_postgres().expect("pg").clone());
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(row) = batches.find(batch_id).await.expect("find batch")
            && row.finished_at.is_some()
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "batch {batch_id} did not finish within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn inferred_config_creates_the_resource_and_staged_rows_land_in_its_table() {
    // The worker claims with `available_at <= now()`. Inside the shared
    // transaction `now()` never catches the wall-clock `available_at`.
    let app = TestApp::spawn_private().await;

    step("inferred_config_creates_resource_fields_and_data_table");
    let cfg = inferred_config();
    kernel::registry_config::Store::new(app.pool.clone())
        .import(&cfg)
        .await
        .expect("import inferred config");

    let resource = Resources::new(app.db())
        .find("people")
        .await
        .expect("find people")
        .expect("people exists");
    assert!(resource.resource.enabled);

    let mut field_names: Vec<&str> = resource.fields.iter().map(|f| f.name.as_str()).collect();
    field_names.sort_unstable();
    assert_eq!(field_names, ["active", "name", "score"]);
    let score = resource
        .fields
        .iter()
        .find(|f| f.name == "score")
        .expect("score field");
    assert_eq!(score.field_type, "number");
    assert_eq!(score.display_name.as_deref(), Some("Score"));

    let (table,): (Option<String>,) = sqlx::query_as("SELECT to_regclass('public.people')::text")
        .fetch_one(app.pg())
        .await
        .unwrap();
    assert_eq!(
        table.as_deref(),
        Some("people"),
        "importing the config provisions the data table"
    );

    step("validated_rows_stage_and_a_worker_inserts_them");
    // 25 rows so the chunking produces ceil(25/10) = 3 jobs.
    let parsed = parsed_rows(25);
    let validated = validate_rows(&parsed, &resource.fields).expect("rows validate");
    assert_eq!(validated.len(), 25);

    let db = app.db();
    let mut tx = db.begin().await.expect("begin");
    let import_id = CsvImports::new(app.db())
        .create_in(
            &mut *tx,
            &CreateCsvImport {
                resource_id: resource.resource.id,
                created_by: None,
                total_rows: 25,
            },
        )
        .await
        .expect("create csv import");
    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap(),
            payload: Value::Object(r.attributes),
        })
        .collect();
    let row_ids = CsvImportRows::new(app.db())
        .create_many_in(&mut *tx, import_id, &row_inputs)
        .await
        .expect("create csv import rows");
    tx.commit().await.expect("commit staging");
    assert_eq!(row_ids.len(), 25);

    let jobs: Vec<ImportBatchJob> = row_ids
        .chunks(ROWS_PER_JOB)
        .map(|chunk| ImportBatchJob {
            import_id,
            row_ids: chunk.to_vec(),
            trace: None,
        })
        .collect();
    assert_eq!(jobs.len(), 3);

    let dispatched = kernel::jobs::PostgresQueue::new(app.pg().clone())
        .dispatch_batch(
            "import:people",
            jobs,
            json!({ "import_id": import_id, "resource": "people" }),
        )
        .await
        .expect("dispatch batch");

    let mut tx = db.begin().await.expect("begin");
    CsvImports::new(app.db())
        .set_batch_id_in(&mut *tx, import_id, dispatched.batch_id)
        .await
        .expect("stamp batch id");
    tx.commit().await.expect("commit batch id");

    let (tx_stop, rx_stop) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = app.pool.clone(); // Pool enum
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(2)
            .queues(vec!["imports".to_owned(), "default".to_owned()])
            .register::<ImportBatchJob>()
            .run(async move {
                let _ = rx_stop.await;
            })
            .await
            .expect("worker run");
    });

    wait_for_batch_finish(&app.pool, dispatched.batch_id, Duration::from_secs(30)).await;

    let (inserted,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM metadata_csv_import_rows WHERE status = 'inserted'")
            .fetch_one(app.pg())
            .await
            .unwrap();
    assert_eq!(inserted, 25, "every staged row should be inserted");

    let (people,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM people")
        .fetch_one(app.pg())
        .await
        .unwrap();
    assert_eq!(people, 25, "every imported row lands in the data table");

    let (name,): (String,) =
        sqlx::query_as("SELECT data->>'name' FROM people ORDER BY data->>'name' LIMIT 1")
            .fetch_one(app.pg())
            .await
            .unwrap();
    assert_eq!(name, "Person 0");

    tx_stop.send(()).unwrap();
    handle.await.unwrap();
}
