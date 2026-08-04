//! Guards `server::jobs::worker` — the allow-list every worker process is
//! built from (`charter work`, `charter serve --worker`, `charter dev`, and the
//! one inside `charter mcp`'s stdio session).
//!
//! Two things have to hold, and both fail silently rather than loudly:
//!
//! 1. Every first-party job type is `register`ed. An unregistered `job_type`
//!    reaching a worker is failed *permanently* — straight to
//!    `queue_failed_jobs`, no retry.
//! 2. Every queue those jobs are dispatched onto is in the worker's queue list.
//!    `queue::Worker::new` polls `"default"` alone, and both first-party jobs
//!    override `Job::QUEUE` — so a worker missing `.queues(...)` leaves them in
//!    `queue_jobs` forever while looking perfectly healthy.
//!
//! Neither is observable from a unit test, and until this file existed nothing
//! in the suite ran `WebhookDeliveryJob` at all.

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
use std::time::{Duration, Instant};

use db::{CreateWebhook, Database, Pool, Webhooks};
use queue::{PostgresQueue, QueueExt};
use serde_json::json;
use server::jobs::{ImportBatchJob, WebhookDeliveryJob};
use sqlx::postgres::PgPoolOptions;
use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres");
    let host = container.get_host().await.expect("container host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect pg");
    db::ensure_schema(&pool, &[ledger::STATEMENTS])
        .await
        .expect("ensure schema");
    DbHarness {
        pool,
        _container: container,
    }
}

async fn wait_until_drained(pool: &Pool, timeout: Duration) {
    let jobs = db::Jobs::new(pool.clone());
    let deadline = Instant::now() + timeout;
    loop {
        let pending = jobs.pending_count().await.expect("pending count");
        if pending == 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{pending} job(s) still queued after {timeout:?} — \
             does server::jobs::QUEUES cover every job's Job::QUEUE?"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Dispatch both first-party job types and run the worker the binary runs, with
/// **no** `.queues(...)` override — so the allow-list's own defaults are what's
/// under test.
///
/// The webhook job is exercised for real against a mock HTTP endpoint. The
/// import job is dispatched with an id that matches no `csv_imports` row, which
/// its handler treats as a no-op `Ok(())`; that still proves the job was
/// claimed off `"imports"`, deserialized, and run, which is what this file is
/// about. Full CSV import behaviour is covered by
/// `crates/server/tests/records_dataplane.rs`.
#[tokio::test]
async fn the_shared_allow_list_runs_every_first_party_job() {
    let db = fresh_db().await;
    let sink = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(header("x-charter-event", "records.created"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&sink)
        .await;

    let port: Arc<dyn Database> = Arc::new(db::Postgres::new(db.pool.clone()));
    let webhook = Webhooks::new(port)
        .create(CreateWebhook {
            name: "sink".to_owned(),
            url: format!("{}/hook", sink.uri()),
            event_pattern: "records.*".to_owned(),
            enabled: Some(true),
            headers: None,
            retry_config: None,
            field_ids: None,
        })
        .await
        .expect("create webhook");

    let queue = PostgresQueue::new(db.pool.clone());
    queue
        .dispatch(WebhookDeliveryJob {
            webhook_id: webhook.id,
            event: "records.created".to_owned(),
            payload: json!({ "id": 1 }),
            // Dispatched directly rather than through `WebhookService`, so
            // there is no originating request span to link back to.
            trace: None,
        })
        .await
        .expect("dispatch webhook delivery");
    queue
        .dispatch(ImportBatchJob {
            import_id: Uuid::new_v4(),
            row_ids: vec![Uuid::new_v4()],
        })
        .await
        .expect("dispatch import batch");

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = db.pool.clone();
    let worker = tokio::spawn(async move {
        server::jobs::worker(worker_pool, otel::noop())
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_until_drained(&db.pool, Duration::from_secs(20)).await;

    tx.send(()).unwrap();
    worker.await.unwrap();

    // A job type the worker doesn't recognise is failed permanently rather than
    // retried, so an empty dead-letter table is what proves registration —
    // draining alone would also be satisfied by two `UnknownJobType` failures.
    let (failed,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_failed_jobs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let errors: Vec<(String, String)> =
        sqlx::query_as("SELECT job_type, last_error FROM queue_failed_jobs")
            .fetch_all(&db.pool)
            .await
            .unwrap();
    assert_eq!(
        failed, 0,
        "jobs landed in the dead-letter table: {errors:?}"
    );

    // `.expect(1)` above is asserted on drop, but assert it here too so the
    // failure names the cause rather than surfacing as a panic in teardown.
    let requests = sink.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests.len(),
        1,
        "the webhook was never delivered — is WebhookDeliveryJob registered?"
    );
}
