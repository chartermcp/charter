//! Schema migrations for every Charter-managed table, embedded from
//! `crates/db/migrations/` and tracked in `metadata_migrations`.
//!
//! To add a migration, create `crates/db/migrations/NNNN_description.sql`
//! with the next number. Never edit a file that has already been applied —
//! sqlx checks its checksum and refuses to run if it's changed.

use sqlx::PgPool;
use sqlx::migrate::Migrate;

use crate::Result;

/// Every schema migration, embedded from `crates/db/migrations/`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Apply any pending migrations. Safe to run repeatedly and from several
/// processes at once (sqlx takes an advisory lock).
pub async fn migrate(pool: &PgPool) -> Result<()> {
    MIGRATOR.run(pool).await.map_err(sqlx::Error::from)?;
    Ok(())
}

/// Where the database schema stands relative to the migrations embedded in
/// this binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationStatus {
    /// Versions the database has applied.
    pub applied: Vec<i64>,
    /// Embedded versions the database has not applied yet, in order.
    pub pending: Vec<i64>,
    /// A migration that failed partway; `migrate` refuses to run until it is
    /// cleared.
    pub dirty: Option<i64>,
}

impl MigrationStatus {
    /// True when every embedded migration is applied and none failed.
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.pending.is_empty() && self.dirty.is_none()
    }
}

/// Compare the migrations table against the embedded set, read-only.
///
/// A database that has never been migrated reports every migration as
/// pending rather than getting a migrations table created.
pub async fn migration_status(pool: &PgPool) -> Result<MigrationStatus> {
    let mut conn = pool.acquire().await?;
    let table_name = MIGRATOR.table_name.as_ref();

    let table_exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(table_name)
        .fetch_one(&mut *conn)
        .await?;

    let (applied, dirty) = if table_exists {
        let dirty = conn
            .dirty_version(table_name)
            .await
            .map_err(sqlx::Error::from)?;
        let applied = conn
            .list_applied_migrations(table_name)
            .await
            .map_err(sqlx::Error::from)?
            .into_iter()
            .map(|m| m.version)
            .collect::<Vec<_>>();
        (applied, dirty)
    } else {
        (Vec::new(), None)
    };

    let pending = MIGRATOR
        .iter()
        .filter(|m| !m.migration_type.is_down_migration())
        .map(|m| m.version)
        .filter(|version| !applied.contains(version))
        .collect();

    Ok(MigrationStatus {
        applied,
        pending,
        dirty,
    })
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
