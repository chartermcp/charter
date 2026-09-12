//! Schema migrations for every Charter-managed table, embedded from
//! `crates/db/migrations/` and tracked in `metadata_migrations`.
//!
//! To add a migration, create `crates/db/migrations/NNNN_description.sql`
//! with the next number. Never edit a file that has already been applied —
//! sqlx checks its checksum and refuses to run if it's changed.

use sqlx::PgPool;

use crate::Result;

/// Every schema migration, embedded from `crates/db/migrations/`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Apply any pending migrations. Safe to run repeatedly and from several
/// processes at once (sqlx takes an advisory lock).
pub async fn migrate(pool: &PgPool) -> Result<()> {
    MIGRATOR.run(pool).await.map_err(sqlx::Error::from)?;
    Ok(())
}

/// Drop every Charter-managed table and apply every migration again.
///
/// **Destructive** — all data in those tables is lost.
pub async fn reset_schema(pool: &PgPool) -> Result<()> {
    drop_schema(pool).await?;
    migrate(pool).await
}

/// Drop every Charter-managed table, plus tables older Charter versions
/// created. Used by tests and `charter migrate --reset`.
pub async fn drop_schema(pool: &PgPool) -> Result<()> {
    sqlx::query("DROP TABLE IF EXISTS metadata_ledger CASCADE")
        .execute(pool)
        .await?;

    // Queue tables, children before parents: csv_import_rows → csv_imports →
    // resources/queue_job_batches, queue_jobs → queue_job_batches.
    for sql in [
        "DROP TABLE IF EXISTS metadata_csv_import_rows CASCADE",
        "DROP TABLE IF EXISTS metadata_csv_imports CASCADE",
        "DROP TABLE IF EXISTS metadata_queue_failed_jobs CASCADE",
        "DROP TABLE IF EXISTS metadata_queue_jobs CASCADE",
        "DROP TABLE IF EXISTS metadata_queue_job_batches CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }

    // Tables Charter used to create and no longer does. Dropped here too, so
    // a reset doesn't strand them. Children first, so each drop finds its
    // parent still present.
    for sql in [
        "DROP TABLE IF EXISTS invitations CASCADE",
        "DROP TABLE IF EXISTS oauth_consents CASCADE",
        "DROP TABLE IF EXISTS oauth_access_tokens CASCADE",
        "DROP TABLE IF EXISTS oauth_applications CASCADE",
        "DROP TABLE IF EXISTS verifications CASCADE",
        "DROP TABLE IF EXISTS metadata_admin_identities CASCADE",
        "DROP TABLE IF EXISTS metadata_service_accounts CASCADE",
        "DROP TABLE IF EXISTS metadata_admins CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }

    // Auth tables, children before parents.
    for sql in [
        "DROP TABLE IF EXISTS metadata_token_throttles CASCADE",
        "DROP TABLE IF EXISTS metadata_api_keys CASCADE",
        "DROP TABLE IF EXISTS metadata_accounts CASCADE",
        "DROP TABLE IF EXISTS metadata_sessions CASCADE",
        "DROP TABLE IF EXISTS metadata_users CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }

    sqlx::query("DROP TABLE IF EXISTS metadata_webhooks CASCADE")
        .execute(pool)
        .await?;

    for sql in [
        "DROP TABLE IF EXISTS metadata_resource_fields CASCADE",
        "DROP TABLE IF EXISTS metadata_fields CASCADE",
        "DROP TABLE IF EXISTS metadata_permissions CASCADE",
        "DROP TABLE IF EXISTS metadata_resources CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }

    // Without this, sqlx thinks the baseline migrations are still applied and
    // `reset_schema` would leave the database empty instead of rebuilt.
    sqlx::query("DROP TABLE IF EXISTS metadata_migrations")
        .execute(pool)
        .await?;

    Ok(())
}
