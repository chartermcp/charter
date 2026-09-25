//! Schema migrations for every Charter-managed table.
//!
//! Postgres migrations live in `crates/db/migrations/`; SQLite mirrors them in
//! `crates/db/migrations_sqlite/`. Both track applied versions in
//! `metadata_migrations`.
//!
//! To add a migration, create the next `NNNN_description.sql` in the matching
//! folder. Never edit a file that has already been applied — sqlx checks its
//! checksum and refuses to run if it's changed.

use sqlx::migrate::Migrate;

use crate::db::{Dialect, Pool, Result};

/// Every Postgres schema migration, embedded from `crates/db/migrations/`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Every SQLite schema migration, embedded from `crates/db/migrations_sqlite/`.
pub static SQLITE_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations_sqlite");

/// Apply any pending migrations for this pool's dialect. Safe to run repeatedly
/// and from several processes at once (sqlx takes a lock).
pub async fn migrate(pool: &Pool) -> Result<()> {
    match pool {
        Pool::Postgres(pg) => MIGRATOR.run(pg).await.map_err(sqlx::Error::from)?,
        Pool::Sqlite(sqlite) => SQLITE_MIGRATOR
            .run(sqlite)
            .await
            .map_err(sqlx::Error::from)?,
    }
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

fn migrator_for(dialect: Dialect) -> &'static sqlx::migrate::Migrator {
    match dialect {
        Dialect::Postgres => &MIGRATOR,
        Dialect::Sqlite => &SQLITE_MIGRATOR,
    }
}

/// Compare the migrations table against the embedded set, read-only.
///
/// A database that has never been migrated reports every migration as
/// pending rather than getting a migrations table created.
pub async fn migration_status(pool: &Pool) -> Result<MigrationStatus> {
    let migrator = migrator_for(pool.dialect());
    let table_name = migrator.table_name.as_ref();

    match pool {
        Pool::Postgres(pg) => {
            let mut conn = pg.acquire().await?;
            let table_exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
                .bind(table_name)
                .fetch_one(&mut *conn)
                .await?;
            status_from_conn(&mut *conn, migrator, table_name, table_exists).await
        }
        Pool::Sqlite(sqlite) => {
            let mut conn = sqlite.acquire().await?;
            let table_exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(
                     SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?
                 )",
            )
            .bind(table_name)
            .fetch_one(&mut *conn)
            .await?;
            status_from_conn(&mut *conn, migrator, table_name, table_exists).await
        }
    }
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
    match pool {
        Pool::Postgres(pg) => drop_schema_postgres(pg).await,
        Pool::Sqlite(sqlite) => drop_schema_sqlite(sqlite).await,
    }
}

async fn drop_schema_postgres(pool: &sqlx::PgPool) -> Result<()> {
    for sql in DROP_TABLES_PG {
        sqlx::query(*sql).execute(pool).await?;
    }
    Ok(())
}

async fn drop_schema_sqlite(pool: &sqlx::SqlitePool) -> Result<()> {
    // No CASCADE on SQLite; children are listed before parents.
    for sql in DROP_TABLES_SQLITE {
        sqlx::query(*sql).execute(pool).await?;
    }
    Ok(())
}

/// Postgres drop list (CASCADE so leftover FKs from older schemas don't block).
const DROP_TABLES_PG: &[&str] = &[
    "DROP TABLE IF EXISTS metadata_ledger CASCADE",
    "DROP TABLE IF EXISTS metadata_csv_import_rows CASCADE",
    "DROP TABLE IF EXISTS metadata_csv_imports CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_failed_jobs CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_jobs CASCADE",
    "DROP TABLE IF EXISTS metadata_queue_job_batches CASCADE",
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

/// SQLite drop list — same order, no CASCADE.
const DROP_TABLES_SQLITE: &[&str] = &[
    "DROP TABLE IF EXISTS metadata_ledger",
    "DROP TABLE IF EXISTS metadata_csv_import_rows",
    "DROP TABLE IF EXISTS metadata_csv_imports",
    "DROP TABLE IF EXISTS metadata_queue_failed_jobs",
    "DROP TABLE IF EXISTS metadata_queue_jobs",
    "DROP TABLE IF EXISTS metadata_queue_job_batches",
    "DROP TABLE IF EXISTS invitations",
    "DROP TABLE IF EXISTS oauth_consents",
    "DROP TABLE IF EXISTS oauth_access_tokens",
    "DROP TABLE IF EXISTS oauth_applications",
    "DROP TABLE IF EXISTS verifications",
    "DROP TABLE IF EXISTS metadata_admin_identities",
    "DROP TABLE IF EXISTS metadata_service_accounts",
    "DROP TABLE IF EXISTS metadata_admins",
    "DROP TABLE IF EXISTS metadata_token_throttles",
    "DROP TABLE IF EXISTS metadata_api_keys",
    "DROP TABLE IF EXISTS metadata_accounts",
    "DROP TABLE IF EXISTS metadata_sessions",
    "DROP TABLE IF EXISTS metadata_users",
    "DROP TABLE IF EXISTS metadata_webhooks",
    "DROP TABLE IF EXISTS metadata_resource_fields",
    "DROP TABLE IF EXISTS metadata_fields",
    "DROP TABLE IF EXISTS metadata_permissions",
    "DROP TABLE IF EXISTS metadata_resources",
    "DROP TABLE IF EXISTS metadata_migrations",
];
