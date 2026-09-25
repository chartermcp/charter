//! Guards `server::jobs::worker`, the job-type allow-list every worker
//! process is built from. An unregistered `job_type` fails permanently
//! instead of retrying, and a job on a queue missing from `.queues(...)` sits
//! in `queue_jobs` forever looking healthy — neither is observable from a unit test.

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

use integration_tests::raw_postgres;
use kernel::db::{CreateWebhook, Database, Pool, Webhooks};
use kernel::jobs::{PostgresQueue, QueueExt};
use serde_json::json;
use server::jobs::{ImportBatchJob, WebhookDeliveryJob};
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres().await;
    DbHarness {
        pool,
        _container: container,
    }
}

async fn wait_until_drained(pool: &Pool, timeout: Duration) {
    let jobs = kernel::db::Jobs::new(pool.as_postgres().expect("pg").clone());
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

/// Dispatches both first-party job types with no `.queues(...)` override, so the
/// allow-list's own defaults are under test. The import job targets a nonexistent
/// `csv_imports` row — its handler no-ops, but that still proves the job was claimed and run.
#[tokio::test]
async fn the_shared_allow_list_runs_every_first_party_job() {
    // The sink below is a loopback address, which the delivery job's SSRF guard
    // refuses unless an operator opts in. Registration, not the guard, is what
    // this test is about.
    //
    // SAFETY: nextest runs each test in its own process, and this happens
    // before the worker (the only reader) is spawned.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS", "true");
    }

    let db = fresh_db().await;
    let sink = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(header("x-charter-event", "records.created"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&sink)
        .await;

    let port: Arc<dyn Database> = Arc::new(kernel::db::Postgres::new(
        db.pool.as_postgres().expect("pg").clone(),
    ));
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

    let queue = PostgresQueue::new(db.pool.as_postgres().expect("pg").clone());
    queue
        .dispatch(WebhookDeliveryJob {
            webhook_id: webhook.id,
            event: "records.created".to_owned(),
            payload: json!({ "id": 1 }),
            // No originating request span (dispatched directly, not via WebhookService).
            trace: None,
        })
        .await
        .expect("dispatch webhook delivery");
    queue
        .dispatch(ImportBatchJob {
            import_id: Uuid::new_v4(),
            row_ids: vec![Uuid::new_v4()],
            // No originating request span (dispatched directly, not via ResourceService).
            trace: None,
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

    // An unrecognised job type fails permanently rather than retrying, so an
    // empty dead-letter table is what proves registration (draining alone
    // would also be satisfied by two `UnknownJobType` failures).
    let (failed,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_failed_jobs")
        .fetch_one(db.pool.as_postgres().expect("pg"))
        .await
        .unwrap();
    let errors: Vec<(String, String)> =
        sqlx::query_as("SELECT job_type, last_error FROM metadata_queue_failed_jobs")
            .fetch_all(db.pool.as_postgres().expect("pg"))
            .await
            .unwrap();
    assert_eq!(
        failed, 0,
        "jobs landed in the dead-letter table: {errors:?}"
    );

    // Re-assert `.expect(1)` here so failure names the cause, not a teardown panic.
    let requests = sink.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests.len(),
        1,
        "the webhook was never delivered — is WebhookDeliveryJob registered?"
    );
}
