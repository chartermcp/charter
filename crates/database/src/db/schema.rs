//! Schema migrations for every Charter-managed table.
//!
//! Postgres migrations live in `crates/database/migrations/`. Applied versions
//! are tracked in `metadata_migrations`.
//!
//! To add a migration, create the next `NNNN_description.sql` in that folder.
//! Never edit a file that has already been applied — sqlx checks its checksum
//! and refuses to run if it's changed.

use sqlx::migrate::Migrate;

use crate::db::{Pool, Result};

/// Every Postgres schema migration, embedded from `crates/database/migrations/`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Apply any pending migrations.
///
/// Safe to run repeatedly and from several processes at once: sqlx takes a
/// lock, and `auth_users` seeding after that lock releases uses a
/// transaction-scoped advisory lock so concurrent seeds serialize cleanly.
pub async fn migrate(pool: &Pool) -> Result<()> {
    MIGRATOR.run(pool.as_postgres()).await.map_err(sqlx::Error::from)?;
    // Seed registry presence for the built-in view created above (or earlier).
    crate::registry::auth_users::ensure_builtin(pool).await?;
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
pub async fn migration_status(pool: &Pool) -> Result<MigrationStatus> {
    let table_name = MIGRATOR.table_name.as_ref();
    let mut conn = pool.as_postgres().acquire().await?;
    let table_exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(table_name)
        .fetch_one(&mut *conn)
        .await?;
    status_from_conn(&mut *conn, &MIGRATOR, table_name, table_exists).await
}

async fn status_from_conn<C>(
    conn: &mut C,
    migrator: &sqlx::migrate::Migrator,
    table_name: &str,
    table_exists: bool,
) -> Result<MigrationStatus>
where
    C: Migrate,
{
    let (applied, dirty) = if table_exists {
        let dirty = conn.dirty_version(table_name).await.map_err(sqlx::Error::from)?;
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

    let pending = migrator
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
pub async fn reset_schema(pool: &Pool) -> Result<()> {
    drop_schema(pool).await?;
    migrate(pool).await
}

/// Drop every Charter-managed table, plus tables older Charter versions
/// created. Used by tests and `charter migrate --reset`.
pub async fn drop_schema(pool: &Pool) -> Result<()> {
    for sql in DROP_TABLES_PG {
        sqlx::query(*sql).execute(pool.as_postgres()).await?;
    }
    Ok(())
}

/// Postgres drop list (CASCADE so leftover FKs from older schemas don't block).
const DROP_TABLES_PG: &[&str] = &[
    "DROP TABLE IF EXISTS metadata_setup_nonce CASCADE",
    "DROP TABLE IF EXISTS metadata_ledger CASCADE",
    "DROP TABLE IF EXISTS metadata_csv_import_rows CASCADE",
    "DROP TABLE IF EXISTS metadata_csv_imports CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_failed_jobs CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_jobs CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_job_batches CASCADE",
    "DROP TABLE IF EXISTS metadata_sso_providers CASCADE",
    "DROP TABLE IF EXISTS metadata_invitations CASCADE",
    "DROP TABLE IF EXISTS metadata_organization_members CASCADE",
    "DROP TABLE IF EXISTS metadata_organizations CASCADE",
    "DROP TABLE IF EXISTS invitations CASCADE",
    "DROP TABLE IF EXISTS oauth_consents CASCADE",
    "DROP TABLE IF EXISTS oauth_access_tokens CASCADE",
    "DROP TABLE IF EXISTS oauth_applications CASCADE",
    "DROP TABLE IF EXISTS verifications CASCADE",
    "DROP TABLE IF EXISTS metadata_admin_identities CASCADE",
    "DROP TABLE IF EXISTS metadata_service_accounts CASCADE",
    "DROP TABLE IF EXISTS metadata_admins CASCADE",
    "DROP TABLE IF EXISTS metadata_token_throttles CASCADE",
    "DROP TABLE IF EXISTS metadata_api_keys CASCADE",
    "DROP TABLE IF EXISTS metadata_accounts CASCADE",
    "DROP TABLE IF EXISTS metadata_sessions CASCADE",
    "DROP TABLE IF EXISTS metadata_users CASCADE",
    "DROP TABLE IF EXISTS metadata_webhooks CASCADE",
    "DROP TABLE IF EXISTS metadata_resource_fields CASCADE",
    "DROP TABLE IF EXISTS metadata_fields CASCADE",
    "DROP TABLE IF EXISTS metadata_permissions CASCADE",
    "DROP TABLE IF EXISTS metadata_resources CASCADE",
    "DROP TABLE IF EXISTS metadata_migrations",
];
