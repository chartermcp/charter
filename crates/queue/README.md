# queue

Postgres- and SQLite-backed background jobs for charter. Laravel-style
`dispatch(Job)` API; workers pull from `metadata_queue_jobs` with
dialect-specific locking (`FOR UPDATE SKIP LOCKED` on Postgres,
`BEGIN IMMEDIATE` on SQLite) so multiple worker processes pulling from the
same queue never collide.

## Why a SQL backend

| Need                                | This crate                                              |
|-------------------------------------|---------------------------------------------------------|
| Durability                          | Rows survive worker restarts                            |
| Multi-worker concurrency            | Postgres: `FOR UPDATE SKIP LOCKED`; SQLite: `BEGIN IMMEDIATE` |
| Crash recovery                      | `reserved_until` doubles as visibility timeout          |
| Retries with backoff                | `available_at` advanced after each failure              |
| Dead-letter inspection              | `metadata_queue_failed_jobs` table                               |

SQLite is intended for single-process / `charter dev` use: writers serialize on
the database lock (`BEGIN IMMEDIATE` on claim), which is enough for a local
worker but not a multi-host fleet. Postgres remains the production path.

Tables (`metadata_queue_jobs`, `metadata_queue_failed_jobs`) live in the `db` crate and are
created by `db::migrate`, which `charter serve`, `charter dev`,
`charter work`, and `charter mcp` all run on startup — so a fresh install needs
no extra setup.

## Quick start

```rust
use std::time::Duration;
use serde::{Serialize, Deserialize};
use queue::{Job, JobContext, JobError, PostgresQueue, QueueExt, Worker};

#[derive(Serialize, Deserialize)]
struct SendEmail {
    to: String,
    subject: String,
}

#[async_trait::async_trait]
impl Job for SendEmail {
    const JOB_TYPE: &'static str = "send_email";
    const QUEUE: &'static str = "default";   // optional, this is the default
    const MAX_ATTEMPTS: i32 = 5;             // optional, default 3

    async fn handle(self, _ctx: JobContext) -> Result<(), JobError> {
        // …send the email…
        Ok(())
    }

    // Optional: override the exponential default.
    fn backoff(attempt: u32) -> Duration {
        Duration::from_secs(u64::from(attempt) * 10)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = db::connect(&db::ConnectOptions::new(database_url)).await?;
    db::migrate(&pool).await?;

    // 1. Dispatch from anywhere that has a pool. The `dispatch*` helpers live on
    //    the `QueueExt` extension trait (imported above).
    let queue = PostgresQueue::new(pool.clone());
    queue.dispatch(SendEmail {
        to: "a@b.com".into(),
        subject: "hi".into(),
    }).await?;

    // 2. Run a worker (typically in a different process / `charter work`).
    Worker::new(pool)
        .queues(vec!["default".into()])
        .concurrency(8)
        .register::<SendEmail>()
        .run(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;

    Ok(())
}
```

## The `Job` trait

```rust
#[async_trait::async_trait]
pub trait Job: Serialize + DeserializeOwned + Send + Sync + 'static {
    const JOB_TYPE: &'static str;          // discriminator, stable across deploys
    const QUEUE: &'static str = "default"; // default queue name
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: JobContext) -> Result<(), JobError>;

    fn backoff(attempt: u32) -> Duration { queue::backoff::exponential(attempt) }
}
```

`JobContext` exposes:

| Field           | Purpose                                              |
|-----------------|------------------------------------------------------|
| `job_id`        | `Uuid` — same id stored in `metadata_queue_jobs.id`           |
| `queue`         | The queue this job was claimed from                  |
| `attempt`       | 1-based attempt number (the one currently running)   |
| `max_attempts`  | What `J::MAX_ATTEMPTS` was at dispatch time          |
| `batch_id`      | `Option<Uuid>` — set when dispatched via `dispatch_batch` |
| `db`            | `Arc<dyn Database>` — for the job's own DB work       |
| `queue_handle`  | `Arc<dyn Queue>` — dispatch follow-up jobs (`use queue::QueueExt`) |
| `otel`          | `Option<otel::Otel>` — metrics handle, `None` unless the worker was built `.with_otel(..)` |

## Dispatching

The `dispatch*` methods come from the `QueueExt` extension trait, so a
`use queue::QueueExt;` must be in scope (this is also what lets you call them on a
stored `Arc<dyn Queue>`).

```rust
use queue::QueueExt;

let q = PostgresQueue::new(pool);

// Run as soon as a worker is free.
q.dispatch(MyJob { … }).await?;

// Same, but onto a non-default queue (overrides J::QUEUE).
q.dispatch_on("priority", MyJob { … }).await?;

// Run no sooner than `delay` from now.
q.dispatch_after(MyJob { … }, Duration::from_secs(60)).await?;
```

The returned `Uuid` is the `metadata_queue_jobs.id` — useful for tests and tracing.

## Workers

`Worker` is a builder. Configure, register every `Job` type it should handle,
then drive it with a shutdown future:

```rust
Worker::new(pool)
    .queues(vec!["default".into(), "priority".into()])
    .concurrency(8)                  // max in-flight jobs (default 4)
    .visibility_timeout(Duration::from_secs(300))  // default 5 min
    .register::<SendEmail>()
    .register::<DeliverWebhook>()
    .run(shutdown_future)
    .await?;
```

What `run` does:

1. Acquires a semaphore permit (capped at `concurrency`).
2. Claims one row with `UPDATE … WHERE id = (SELECT … FOR UPDATE SKIP LOCKED LIMIT 1)`.
3. Spawns a Tokio task inside `tracing::info_span!("queue.job", …)`.
4. On `Ok(())` → deletes the row. On `Err` → either reschedules with
   `J::backoff` or moves the row to `metadata_queue_failed_jobs` once `MAX_ATTEMPTS`
   is exhausted.
5. On shutdown: stops claiming, waits for in-flight tasks to drain.

### Visibility timeout & crash recovery

A claim writes `reserved_until = now() + visibility_timeout`. If the worker
dies before completing the job, the row becomes claimable again automatically
once `reserved_until` is in the past — no separate sweeper needed. Set the
timeout longer than any job you expect to legitimately take.

## Errors

```rust
async fn handle(self, _ctx: JobContext) -> Result<(), JobError> {
    do_work().await.map_err(|e| JobError::msg(e.to_string()))?;
    Ok(())
}
```

`JobError::Message` carries the string written to `metadata_queue_jobs.last_error`
(and to `metadata_queue_failed_jobs.last_error` once attempts are exhausted).
`JobError::Other` boxes any `std::error::Error` for convenience.

`queue::Error` is what dispatch and worker entry points return — wraps
`db::Error`, serde errors, and unknown-job-type lookups.

## Schema

Created by `db::migrate`:

```sql
metadata_queue_jobs (
    id              uuid PK,
    queue           text  NOT NULL DEFAULT 'default',
    job_type        text  NOT NULL,
    payload         jsonb NOT NULL DEFAULT '{}',
    attempts        integer NOT NULL DEFAULT 0,
    max_attempts    integer NOT NULL DEFAULT 3,
    available_at    timestamptz NOT NULL DEFAULT now(),
    reserved_until  timestamptz,        -- NULL = claimable
    reserved_by     text,               -- worker id, forensics
    last_error      text,
    created_at      timestamptz NOT NULL DEFAULT now()
)

metadata_queue_failed_jobs (
    id          uuid PK,           -- preserved from metadata_queue_jobs
    queue       text NOT NULL,
    job_type    text NOT NULL,
    payload     jsonb NOT NULL,
    attempts    integer NOT NULL,
    last_error  text NOT NULL,
    failed_at   timestamptz NOT NULL DEFAULT now()
)
```

The hot-path index is partial — only unclaimed rows are indexed:

```sql
CREATE INDEX metadata_idx_queue_jobs_claim
    ON metadata_queue_jobs (queue, available_at)
    WHERE reserved_until IS NULL;
```

The claim query (`db::Jobs::claim`):

```sql
UPDATE metadata_queue_jobs
SET reserved_until = now() + ($1 * interval '1 second'),
    reserved_by    = $2,
    attempts       = attempts + 1
WHERE id = (
    SELECT id FROM metadata_queue_jobs
    WHERE queue = ANY($3)
      AND available_at <= now()
      AND (reserved_until IS NULL OR reserved_until < now())
    ORDER BY available_at
    FOR UPDATE SKIP LOCKED
    LIMIT 1
)
RETURNING id, queue, job_type, payload, attempts, max_attempts;
```

For low-level row access (operator tooling, custom dashboards), use
`db::Jobs` directly; it exposes `enqueue`, `claim`, `complete`, `fail`,
`pending_count`, `failed_count`.

## CLI

The `charter` binary ships a worker subcommand:

```sh
charter work                                        # every first-party queue
charter work --queue webhooks --concurrency 8        # one queue, more in flight
charter work --queue imports --visibility-timeout 900
```

Two other commands run the same worker in-process, for deployments that don't
want a second process:

```sh
charter serve               # worker on by default; pass --no-worker to disable
charter serve --no-worker   # HTTP only; run `charter work` separately to scale jobs
charter dev                 # always on
charter mcp                 # always on — nothing else would drain the queue
```

Register first-party jobs in `crates/server/src/jobs/mod.rs`'s `worker()` —
that single function is the project's allow-list for which `Job` types a worker
process will handle, and `QUEUES` beside it is the queue set they're claimed
from. Both halves matter: a `Job` whose `QUEUE` is missing from `QUEUES` is
never claimed, and a `job_type` with no `register` call is failed permanently
rather than retried.
