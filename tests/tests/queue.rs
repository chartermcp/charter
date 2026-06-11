//! End-to-end tests for the background-job queue: dispatch via the public
//! `Queue` API, run a real `Worker` against a testcontainers Postgres, and
//! observe persistence in `job_runs` (a per-test scratch table the jobs write
//! into). These tests exercise the FOR UPDATE SKIP LOCKED contract in
//! anger — particularly the two-worker case, which would surface any
//! double-claim bug as duplicate rows.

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

use async_trait::async_trait;
use db::Pool;
use queue::{Job, JobContext, JobError, PostgresQueue, QueueExt, Worker};
use serde::{Deserialize, Serialize};
use serde_json::json;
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
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS job_runs (
            id    bigserial PRIMARY KEY,
            value bigint    NOT NULL,
            seen_at timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&pool)
    .await
    .expect("create job_runs");
    DbHarness {
        pool,
        _container: container,
    }
}

async fn wait_until_drained(pool: &Pool, timeout: Duration) {
    let jobs = db::Jobs::new(pool.clone());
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

// ---------------------------------------------------------------------------
// CounterJob: writes its value into `job_runs`. Used by the basic and
// many-jobs tests.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct CounterJob {
    value: i64,
}

#[async_trait]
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

// ---------------------------------------------------------------------------
// FlakyJob: fails the first two attempts, succeeds on the third. Used to
// verify retry-with-backoff lands the row eventually and records `attempts`.
// ---------------------------------------------------------------------------

static FLAKY_ATTEMPTS: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize, Deserialize)]
struct FlakyJob;

#[async_trait]
impl Job for FlakyJob {
    const JOB_TYPE: &'static str = "test.flaky";
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: JobContext) -> Result<(), JobError> {
        let n = FLAKY_ATTEMPTS.fetch_add(1, Ordering::SeqCst) + 1;
        if n < 3 {
            return Err(JobError::msg(format!("not yet (attempt {n})")));
        }
        ctx.db
            .execute(
                "INSERT INTO job_runs (value) VALUES ($1)",
                &[json!(ctx.attempt)],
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn dispatches_and_runs_jobs() {
    let db = fresh_db().await;
    let queue = PostgresQueue::new(db.pool.clone());

    for v in 0..10 {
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

    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM job_runs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(rows, 10, "every dispatched job should have written a row");

    tx.send(()).unwrap();
    handle.await.unwrap();
}

#[tokio::test]
async fn retries_with_backoff_then_succeeds() {
    FLAKY_ATTEMPTS.store(0, Ordering::SeqCst);

    let db = fresh_db().await;
    let queue = PostgresQueue::new(db.pool.clone());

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
    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM job_runs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1, "exactly one successful row after retries");

    let (failed,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_failed_jobs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(failed, 0, "should not have landed in queue_failed_jobs");

    tx.send(()).unwrap();
    handle.await.unwrap();
}

const N_FOR_TWO_WORKERS: i64 = 100;

#[tokio::test]
async fn two_workers_never_double_process() {
    let db = fresh_db().await;
    let queue = PostgresQueue::new(db.pool.clone());

    for v in 0..N_FOR_TWO_WORKERS {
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

    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM job_runs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        rows, N_FOR_TWO_WORKERS,
        "FOR UPDATE SKIP LOCKED must give exactly-once delivery (no duplicates)"
    );
    let (distinct,): (i64,) = sqlx::query_as("SELECT COUNT(DISTINCT value) FROM job_runs")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        distinct, N_FOR_TWO_WORKERS,
        "every dispatched value should appear exactly once"
    );

    tx_a.send(()).unwrap();
    tx_b.send(()).unwrap();
    a.await.unwrap();
    b.await.unwrap();
}
