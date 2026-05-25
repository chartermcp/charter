//! Schema setup for the background-job queue tables.
//!
//! `queue_jobs` holds pending and in-flight work; `queue_failed_jobs` is the
//! dead-letter table once `attempts >= max_attempts`. The partial index on
//! `(queue, available_at) WHERE reserved_until IS NULL` is what makes the
//! `FOR UPDATE SKIP LOCKED` claim cheap.

use sqlx::PgPool;

use crate::Result;

pub(crate) async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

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
            created_at      timestamptz NOT NULL DEFAULT now()
        )",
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

    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_queue_jobs_claim
            ON queue_jobs (queue, available_at)
            WHERE reserved_until IS NULL",
        "CREATE INDEX IF NOT EXISTS idx_queue_failed_jobs_queue
            ON queue_failed_jobs (queue, failed_at DESC)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

pub(crate) async fn drop_schema(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS queue_failed_jobs CASCADE",
        "DROP TABLE IF EXISTS queue_jobs CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
