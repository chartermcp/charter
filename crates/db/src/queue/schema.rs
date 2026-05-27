//! Schema setup for the background-job queue tables.
//!
//! `queue_jobs` holds pending and in-flight work; `queue_failed_jobs` is the
//! dead-letter table once `attempts >= max_attempts`. The partial index on
//! `(queue, available_at) WHERE reserved_until IS NULL` is what makes the
//! `FOR UPDATE SKIP LOCKED` claim cheap.
//!
//! `queue_job_batches` mirrors Laravel's `job_batches` table. Jobs dispatched
//! as part of a batch carry `queue_jobs.batch_id`; the runner updates the
//! batch counters on terminal outcomes.
//!
//! `csv_imports` / `csv_import_rows` back the `/v1/{resource}/import` endpoint.
//! The handler stages every validated row into `csv_import_rows`, then
//! dispatches a `queue_job_batches` of `ImportBatchJob`s that each insert ≤10
//! rows.

use sqlx::PgPool;

use crate::Result;

pub(crate) async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS queue_job_batches (
            id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name              text NOT NULL,
            total_jobs        integer NOT NULL,
            pending_jobs      integer NOT NULL,
            failed_jobs       integer NOT NULL DEFAULT 0,
            failed_job_ids    jsonb NOT NULL DEFAULT '[]'::jsonb,
            options           jsonb NOT NULL DEFAULT '{}'::jsonb,
            cancelled_at      timestamptz,
            created_at        timestamptz NOT NULL DEFAULT now(),
            finished_at       timestamptz
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS queue_jobs (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            queue           text NOT NULL DEFAULT 'default',
            job_type        text NOT NULL,
            payload         jsonb NOT NULL DEFAULT '{}'::jsonb,
            attempts        integer NOT NULL DEFAULT 0,
            max_attempts    integer NOT NULL DEFAULT 3,
            available_at    timestamptz NOT NULL DEFAULT now(),
            reserved_until  timestamptz,
            reserved_by     text,
            last_error      text,
            batch_id        uuid REFERENCES queue_job_batches(id) ON DELETE SET NULL,
            created_at      timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    // Existing deployments predate the `batch_id` column; add it idempotently
    // so `ensure_schema` stays safe to call against an upgraded database.
    sqlx::query(
        r"ALTER TABLE queue_jobs
            ADD COLUMN IF NOT EXISTS batch_id uuid
            REFERENCES queue_job_batches(id) ON DELETE SET NULL",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS queue_failed_jobs (
            id            uuid PRIMARY KEY,
            queue         text NOT NULL,
            job_type      text NOT NULL,
            payload       jsonb NOT NULL,
            attempts      integer NOT NULL,
            last_error    text NOT NULL,
            failed_at     timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS csv_imports (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id     uuid NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
            batch_id        uuid REFERENCES queue_job_batches(id) ON DELETE SET NULL,
            created_by      uuid,
            total_rows      integer NOT NULL,
            status          text NOT NULL DEFAULT 'pending',
            created_at      timestamptz NOT NULL DEFAULT now(),
            finished_at     timestamptz
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS csv_import_rows (
            id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            import_id           uuid NOT NULL REFERENCES csv_imports(id) ON DELETE CASCADE,
            row_index           integer NOT NULL,
            payload             jsonb NOT NULL,
            status              text NOT NULL DEFAULT 'pending',
            error               text,
            inserted_record_id  uuid,
            created_at          timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_queue_jobs_claim
            ON queue_jobs (queue, available_at)
            WHERE reserved_until IS NULL",
        "CREATE INDEX IF NOT EXISTS idx_queue_jobs_batch
            ON queue_jobs (batch_id)
            WHERE batch_id IS NOT NULL",
        "CREATE INDEX IF NOT EXISTS idx_queue_failed_jobs_queue
            ON queue_failed_jobs (queue, failed_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_queue_job_batches_unfinished
            ON queue_job_batches (created_at DESC)
            WHERE finished_at IS NULL",
        "CREATE INDEX IF NOT EXISTS idx_csv_import_rows_import
            ON csv_import_rows (import_id, status)",
        "CREATE INDEX IF NOT EXISTS idx_csv_imports_resource
            ON csv_imports (resource_id, created_at DESC)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

pub(crate) async fn drop_schema(pool: &PgPool) -> Result<()> {
    // Order matters: child tables before parents because of the FK chain
    // csv_import_rows → csv_imports → resources/queue_job_batches,
    // queue_jobs → queue_job_batches.
    for sql in [
        "DROP TABLE IF EXISTS csv_import_rows CASCADE",
        "DROP TABLE IF EXISTS csv_imports CASCADE",
        "DROP TABLE IF EXISTS queue_failed_jobs CASCADE",
        "DROP TABLE IF EXISTS queue_jobs CASCADE",
        "DROP TABLE IF EXISTS queue_job_batches CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
