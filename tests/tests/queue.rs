//! End-to-end tests for the background-job queue: dispatch via the public
//! `Queue` API, run a real `Worker` against a testcontainers Postgres, and
//! observe persistence in `job_runs`. Exercises the FOR UPDATE SKIP LOCKED
//! contract, particularly the two-worker case (surfaces double-claim bugs).
//!
//! All three steps share one Postgres container and one `job_runs` table;
//! each dispatches into its own value range (1000s/2000s/3000s) so `job_runs`
//! assertions can be scoped to a step's own rows without truncating between
//! steps.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use integration_tests::{raw_postgres, step};
use kernel::db::Pool;
use kernel::jobs::{Job, JobContext, JobError, PostgresQueue, QueueExt, Worker};
use serde::{Deserialize, Serialize};
use serde_json::json;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres().await;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS job_runs (
            id    bigserial PRIMARY KEY,
            value bigint    NOT NULL,
            seen_at timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(pool.as_postgres().expect("pg"))
    .await
    .expect("create job_runs");
    DbHarness {
        pool,
        _container: container,
    }
}

async fn wait_until_drained(pool: &Pool, timeout: Duration) {
    let jobs = kernel::db::Jobs::new(pool.as_postgres().expect("pg").clone());
    let deadline = Instant::now() + timeout;
    loop {
        let pending = jobs.pending_count().await.expect("count");
        if pending == 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "queue did not drain within {timeout:?}; {pending} pending"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Count `job_runs` rows with `value` in `[lo, hi)`, so each step can assert
/// on just the rows its own dispatched value range produced.
async fn count_job_runs_in_range(pool: &Pool, lo: i64, hi: i64) -> i64 {
    let (n,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM job_runs WHERE value >= $1 AND value < $2")
            .bind(lo)
            .bind(hi)
            .fetch_one(pool.as_postgres().expect("pg"))
            .await
            .unwrap();
    n
}

async fn count_distinct_job_runs_in_range(pool: &Pool, lo: i64, hi: i64) -> i64 {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(DISTINCT value) FROM job_runs WHERE value >= $1 AND value < $2",
    )
    .bind(lo)
    .bind(hi)
    .fetch_one(pool.as_postgres().expect("pg"))
    .await
    .unwrap();
    n
}

#[derive(Serialize, Deserialize)]
struct CounterJob {
    value: i64,
}

impl Job for CounterJob {
    const JOB_TYPE: &'static str = "test.counter";

    async fn handle(self, ctx: JobContext) -> Result<(), JobError> {
        ctx.db
            .execute(
                "INSERT INTO job_runs (value) VALUES ($1)",
                &[json!(self.value)],
            )
            .await
            .map_err(|e| JobError::msg(e.to_string()))?;
        Ok(())
    }
}

// Fails the first two attempts, succeeds on the third; verifies
// retry-with-backoff lands the row eventually.
static FLAKY_ATTEMPTS: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize, Deserialize)]
struct FlakyJob;

impl Job for FlakyJob {
    const JOB_TYPE: &'static str = "test.flaky";
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: JobContext) -> Result<(), JobError> {
        let n = FLAKY_ATTEMPTS.fetch_add(1, Ordering::SeqCst) + 1;
        if n < 3 {
            return Err(JobError::msg(format!("not yet (attempt {n})")));
        }
        // Lands in the 2000s range so it's distinguishable from the other
        // steps' `job_runs` rows.
        ctx.db
            .execute(
                "INSERT INTO job_runs (value) VALUES ($1)",
                &[json!(2000 + i64::from(ctx.attempt))],
            )
            .await
            .map_err(|e| JobError::msg(e.to_string()))?;
        Ok(())
    }

    fn backoff(_attempt: u32) -> Duration {
        // Tests can't wait seconds; the real default is exponential from 1s.
        Duration::from_millis(50)
    }
}

async fn step_dispatches_and_runs_jobs(db: &DbHarness) {
    step("dispatches_and_runs_jobs");
    let queue = PostgresQueue::new(db.pool.as_postgres().expect("pg").clone());

    for v in 1000..1010 {
        queue
            .dispatch(CounterJob { value: v })
            .await
            .expect("dispatch");
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = db.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(4)
            .register::<CounterJob>()
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_until_drained(&db.pool, Duration::from_secs(10)).await;

    let rows = count_job_runs_in_range(&db.pool, 1000, 2000).await;
    assert_eq!(rows, 10, "every dispatched job should have written a row");

    tx.send(()).unwrap();
    handle.await.unwrap();
}

async fn step_retries_with_backoff_then_succeeds(db: &DbHarness) {
    step("retries_with_backoff_then_succeeds");
    FLAKY_ATTEMPTS.store(0, Ordering::SeqCst);

    let queue = PostgresQueue::new(db.pool.as_postgres().expect("pg").clone());
    queue.dispatch(FlakyJob).await.expect("dispatch");

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker_pool = db.pool.clone();
    let handle = tokio::spawn(async move {
        Worker::new(worker_pool)
            .concurrency(1)
            .register::<FlakyJob>()
            .run(async move {
                let _ = rx.await;
            })
            .await
            .expect("worker run");
    });

    wait_until_drained(&db.pool, Duration::from_secs(10)).await;

    assert_eq!(
        FLAKY_ATTEMPTS.load(Ordering::SeqCst),
        3,
        "should have made exactly three attempts"
    );
    let rows = count_job_runs_in_range(&db.pool, 2000, 3000).await;
    assert_eq!(rows, 1, "exactly one successful row after retries");

    let (failed,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_failed_jobs WHERE job_type = $1")
            .bind(FlakyJob::JOB_TYPE)
            .fetch_one(db.pool.as_postgres().expect("pg"))
            .await
            .unwrap();
    assert_eq!(failed, 0, "should not have landed in queue_failed_jobs");

    tx.send(()).unwrap();
    handle.await.unwrap();
}

const N_FOR_TWO_WORKERS: i64 = 100;

async fn step_two_workers_never_double_process(db: &DbHarness) {
    step("two_workers_never_double_process");
    let queue = PostgresQueue::new(db.pool.as_postgres().expect("pg").clone());

    for v in 3000..3000 + N_FOR_TWO_WORKERS {
        queue
            .dispatch(CounterJob { value: v })
            .await
            .expect("dispatch");
    }

    let (tx_a, rx_a) = tokio::sync::oneshot::channel::<()>();
    let (tx_b, rx_b) = tokio::sync::oneshot::channel::<()>();
    let a_pool = db.pool.clone();
    let b_pool = db.pool.clone();
    let a = tokio::spawn(async move {
        Worker::new(a_pool)
            .concurrency(4)
            .register::<CounterJob>()
            .run(async move {
                let _ = rx_a.await;
            })
            .await
            .expect("worker a");
    });
    let b = tokio::spawn(async move {
        Worker::new(b_pool)
            .concurrency(4)
            .register::<CounterJob>()
            .run(async move {
                let _ = rx_b.await;
            })
            .await
            .expect("worker b");
    });

    wait_until_drained(&db.pool, Duration::from_secs(20)).await;

    let rows = count_job_runs_in_range(&db.pool, 3000, 3000 + N_FOR_TWO_WORKERS).await;
    assert_eq!(
        rows, N_FOR_TWO_WORKERS,
        "FOR UPDATE SKIP LOCKED must give exactly-once delivery (no duplicates)"
    );
    let distinct = count_distinct_job_runs_in_range(&db.pool, 3000, 3000 + N_FOR_TWO_WORKERS).await;
    assert_eq!(
        distinct, N_FOR_TWO_WORKERS,
        "every dispatched value should appear exactly once"
    );

    tx_a.send(()).unwrap();
    tx_b.send(()).unwrap();
    a.await.unwrap();
    b.await.unwrap();
}

#[tokio::test]
async fn queue_dispatch_retry_and_concurrency() {
    let db = fresh_db().await;

    step_dispatches_and_runs_jobs(&db).await;
    step_retries_with_backoff_then_succeeds(&db).await;
    step_two_workers_never_double_process(&db).await;
}
