//! Laravel-style job batch tracking: `Queue::dispatch_batch` plus the worker
//! finalization path. Verifies that:
//!
//! - Every job in a batch decrements `pending_jobs` exactly once on a
//!   terminal outcome (success OR permanent failure — not on retry).
//! - The failing job's id lands in `failed_job_ids` and `failed_jobs` is
//!   incremented.
//! - `finished_at` stamps when `pending_jobs` hits zero.
//! - Cancelling a batch makes the worker skip remaining jobs without
//!   running their handler.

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

use async_trait::async_trait;
use db::{Batches, Pool};
use queue::{Job, JobContext, JobError, PostgresQueue, QueueExt, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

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
    db::ensure_schema(&pool, &[]).await.expect("ensure schema");
    DbHarness {
        pool,
        _container: container,
    }
}

async fn wait_for_batch_finish(batches: &Batches, batch_id: uuid::Uuid, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let row = batches.find(batch_id).await.expect("find batch");
        if let Some(b) = row {
            if b.finished_at.is_some() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "batch did not finish within {timeout:?}: pending={} failed={}",
                b.pending_jobs,
                b.failed_jobs
            );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

// ---------------------------------------------------------------------------
// BatchedJob: every Nth value fails permanently (MAX_ATTEMPTS = 1), the rest
// succeed silently. Lets a single test drive both "success → record_success"
// and "permanent failure → record_failure" branches in one batch.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct BatchedJob {
    value: i64,
    fail: bool,
}

#[async_trait]
impl Job for BatchedJob {
    const JOB_TYPE: &'static str = "test.batched";
    // No retries — a failing job goes straight to permanent failure so the
    // batch counters update immediately and the test doesn't have to wait
    // for backoff.
    const MAX_ATTEMPTS: i32 = 1;

    async fn handle(self, _ctx: JobContext) -> Result<(), JobError> {
        if self.fail {
            Err(JobError::msg(format!(
                "intentional failure for value={}",
                self.value
            )))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn dispatch_batch_finalizes_counters() {
    let db = fresh_db().await;
    let queue = PostgresQueue::new(db.pool.clone());
    let batches = Batches::new(db.pool.clone());

    // 25 jobs, every 7th fails → 4 failures, 21 successes.
    let jobs: Vec<BatchedJob> = (0..25_i64)
        .map(|v| BatchedJob {
            value: v,
            fail: v % 7 == 0 && v != 0, // 7, 14, 21
        })
        .collect();
    let expected_failures =
        i32::try_from(jobs.iter().filter(|j| j.fail).count()).expect("failures fit in i32");
    let total = i32::try_from(jobs.len()).expect("total fits in i32");

    let dispatched = queue
        .dispatch_batch("test-batch", jobs, json!({ "kind": "test" }))
        .await
        .expect("dispatch_batch");

    let initial = batches.find(dispatched.batch_id).await.unwrap().unwrap();
    assert_eq!(initial.total_jobs, total);
    assert_eq!(initial.pending_jobs, total);
    assert_eq!(initial.failed_jobs, 0);
    assert!(initial.finished_at.is_none());
    assert_eq!(initial.options, json!({ "kind": "test" }));

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = db.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(4)
            .queues(vec!["default".to_owned()])
            .register::<BatchedJob>()
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_for_batch_finish(&batches, dispatched.batch_id, Duration::from_secs(15)).await;

    let final_row = batches.find(dispatched.batch_id).await.unwrap().unwrap();
    assert_eq!(
        final_row.pending_jobs, 0,
        "every job should have terminated"
    );
    assert_eq!(final_row.failed_jobs, expected_failures);
    let failed_ids = final_row.failed_job_ids.as_array().expect("failed_job_ids");
    assert_eq!(
        i32::try_from(failed_ids.len()).expect("len fits"),
        expected_failures,
        "every permanently failed job id is recorded"
    );

    tx.send(()).unwrap();
    handle.await.unwrap();
}

// ---------------------------------------------------------------------------
// CancellableJob: increments a shared counter to prove it ran. Used by the
// cancel test to assert that cancelled batches' remaining jobs are dropped
// without invoking the handler.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct CancellableJob;

#[async_trait]
impl Job for CancellableJob {
    const JOB_TYPE: &'static str = "test.cancellable";
    const MAX_ATTEMPTS: i32 = 1;

    async fn handle(self, ctx: JobContext) -> Result<(), JobError> {
        sqlx::query("INSERT INTO cancel_runs DEFAULT VALUES")
            .execute(&ctx.pool)
            .await
            .map_err(|e| JobError::msg(e.to_string()))?;
        Ok(())
    }
}

#[tokio::test]
async fn cancelled_batch_skips_remaining_jobs() {
    let db = fresh_db().await;
    sqlx::query("CREATE TABLE cancel_runs (id bigserial PRIMARY KEY)")
        .execute(&db.pool)
        .await
        .expect("create cancel_runs");

    let queue = PostgresQueue::new(db.pool.clone());
    let batches = Batches::new(db.pool.clone());

    let jobs: Vec<CancellableJob> = (0..10).map(|_| CancellableJob).collect();
    let dispatched = queue
        .dispatch_batch("cancel-test", jobs, Value::Null)
        .await
        .expect("dispatch_batch");

    // Cancel before the worker starts; every job should be skipped.
    assert!(
        batches.cancel(dispatched.batch_id).await.expect("cancel"),
        "first cancel should report a change"
    );

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = db.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(2)
            .queues(vec!["default".to_owned()])
            .register::<CancellableJob>()
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    // Wait until the queue is drained (cancelled jobs are completed
    // immediately without running the handler).
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (pending,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM queue_jobs WHERE batch_id = $1")
                .bind(dispatched.batch_id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        if pending == 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "cancelled jobs did not drain: {pending} pending"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (runs,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM cancel_runs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(runs, 0, "no job in a cancelled batch should run");

    tx.send(()).unwrap();
    handle.await.unwrap();
}
