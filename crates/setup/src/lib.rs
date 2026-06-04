#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod middleware;
mod state;

pub use middleware::require_setup;
pub use state::SetupState;

use chrono::NaiveDate;
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Cluster-wide advisory-lock key serializing concurrent install attempts.
/// The constant spells `SNAPSETP` in ASCII; the bit pattern is reinterpreted
/// as `i64` because that's the type Postgres' `pg_advisory_*` functions take.
#[allow(clippy::cast_possible_wrap)] // deliberate bit-pattern reinterpretation
const ADVISORY_LOCK_KEY: i64 = 0x534E_4150_5345_5450_u64 as i64;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

const QUERY: &str = "SELECT installed_at, started_at, installed_by, \
                     installed_version, api_name, api_description FROM setup";

#[derive(Debug, Clone, FromRow)]
struct SetupRow {
    installed_at: Option<NaiveDate>,
    started_at: Option<NaiveDate>,
    installed_by: Option<Uuid>,
    installed_version: Option<String>,
    api_name: Option<String>,
    api_description: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SetupResult {
    /// True only once the wizard has completed and `installed_at` is stamped.
    pub is_installed: bool,
    pub installed_at: Option<NaiveDate>,
    pub started_at: Option<NaiveDate>,
    /// UUID of the first admin user who completed setup.
    pub installed_by: Option<Uuid>,
    pub installed_version: Option<String>,
    pub api_name: Option<String>,
    pub api_description: Option<String>,
}

impl From<SetupRow> for SetupResult {
    fn from(row: SetupRow) -> Self {
        Self {
            is_installed: row.installed_at.is_some(),
            installed_at: row.installed_at,
            started_at: row.started_at,
            installed_by: row.installed_by,
            installed_version: row.installed_version,
            api_name: row.api_name,
            api_description: row.api_description,
        }
    }
}

#[derive(Clone)]
pub struct Setup {
    pool: PgPool,
}

impl Setup {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Fetch the current setup state. Returns a result with `is_installed:
    /// false` and all `None` fields when no setup row exists yet (pre-wizard).
    pub async fn is_installed(&self) -> Result<SetupResult> {
        let row = sqlx::query_as::<_, SetupRow>(QUERY)
            .fetch_optional(&self.pool)
            .await?;

        Ok(row.map(SetupResult::from).unwrap_or_default())
    }

    /// Begin a transaction and take the cluster-wide install advisory lock.
    ///
    /// A session-level lock (`pg_advisory_lock`) is unsuitable here: sqlx
    /// returns the connection to the pool without closing it, so the lock
    /// would outlive the request and never release. The transaction-scoped
    /// `pg_advisory_xact_lock` releases automatically on commit, rollback, or
    /// drop. Concurrent callers block inside this call until the holder's
    /// transaction ends.
    pub async fn lock(&self) -> Result<LockedInstall> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ADVISORY_LOCK_KEY)
            .execute(&mut *tx)
            .await?;
        Ok(LockedInstall { tx })
    }
}

/// Fields stamped onto the singleton `setup` row when installation completes.
#[derive(Debug, Clone)]
pub struct CompleteInstall {
    /// The first admin user created during setup.
    pub installed_by: Uuid,
    /// The Snaapi version that performed the install (gates future migrations).
    pub installed_version: String,
    /// Operator-supplied display name for this API. Optional — the install
    /// payload doesn't carry it, so it's typically set later via config import.
    pub api_name: Option<String>,
    /// Operator-supplied description for this API. Optional.
    pub api_description: Option<String>,
}

/// Holds the install advisory lock for the lifetime of a transaction.
///
/// Drop it without calling [`complete`](LockedInstall::complete) to roll back
/// and release the lock; call `complete` to stamp the row and commit.
pub struct LockedInstall {
    tx: Transaction<'static, Postgres>,
}

impl LockedInstall {
    /// Re-read installed state *inside* the lock. A caller that lost the race
    /// for the lock sees the winner's committed row here and can bail before
    /// creating any orphaned user rows.
    pub async fn is_installed(&mut self) -> Result<bool> {
        let row = sqlx::query_as::<_, SetupRow>(QUERY)
            .fetch_optional(&mut *self.tx)
            .await?;
        Ok(row.is_some_and(|r| r.installed_at.is_some()))
    }

    /// Stamp the setup row and commit, releasing the lock. `ON CONFLICT DO
    /// NOTHING` is a backstop against the `_setup_singleton` partial unique
    /// index; the advisory lock plus the in-lock `is_installed` re-check are
    /// the primary serialization mechanism.
    pub async fn complete(mut self, input: CompleteInstall) -> Result<()> {
        sqlx::query(
            "INSERT INTO setup (started_at, installed_at, installed_by, \
             installed_version, api_name, api_description) \
             VALUES (CURRENT_DATE, CURRENT_DATE, $1, $2, $3, $4) \
             ON CONFLICT DO NOTHING",
        )
        .bind(input.installed_by)
        .bind(&input.installed_version)
        .bind(&input.api_name)
        .bind(&input.api_description)
        .execute(&mut *self.tx)
        .await?;
        self.tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::postgres::PgPoolOptions;
    use testcontainers::ImageExt;
    use testcontainers::runners::AsyncRunner;
    use testcontainers_modules::postgres::Postgres;

    use uuid::Uuid;

    use super::{CompleteInstall, Setup};

    async fn setup_pool() -> (sqlx::PgPool, testcontainers::ContainerAsync<Postgres>) {
        let container = Postgres::default()
            .with_tag("17-alpine")
            .start()
            .await
            .expect("start postgres container");
        let host = container.get_host().await.expect("host");
        let port = container.get_host_port_ipv4(5432).await.expect("port");
        let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&url)
            .await
            .expect("connect");
        db::ensure_schema(&pool, &[]).await.expect("schema");
        (pool, container)
    }

    #[tokio::test]
    async fn not_installed_when_table_is_empty() {
        let (pool, _c) = setup_pool().await;
        let result = Setup::new(pool).is_installed().await.expect("is_installed");
        assert!(!result.is_installed);
        assert!(result.started_at.is_none());
        assert!(result.installed_at.is_none());
    }

    #[tokio::test]
    async fn started_but_not_installed() {
        let (pool, _c) = setup_pool().await;
        sqlx::query("INSERT INTO setup (started_at) VALUES (CURRENT_DATE)")
            .execute(&pool)
            .await
            .expect("insert");
        let result = Setup::new(pool).is_installed().await.expect("is_installed");
        assert!(!result.is_installed);
        assert!(result.started_at.is_some());
        assert!(result.installed_at.is_none());
    }

    #[tokio::test]
    async fn installed_when_installed_at_is_set() {
        let (pool, _c) = setup_pool().await;
        sqlx::query(
            "INSERT INTO setup (started_at, installed_at) VALUES (CURRENT_DATE, CURRENT_DATE)",
        )
        .execute(&pool)
        .await
        .expect("insert");
        let result = Setup::new(pool).is_installed().await.expect("is_installed");
        assert!(result.is_installed);
        assert!(result.installed_at.is_some());
        assert!(result.started_at.is_some());
    }

    /// Insert a minimal user so `setup.installed_by`'s FK is satisfied.
    async fn insert_user(pool: &sqlx::PgPool) -> Uuid {
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO users (name, email) VALUES ('Admin', 'admin@example.com') RETURNING id",
        )
        .fetch_one(pool)
        .await
        .expect("insert user")
    }

    #[tokio::test]
    async fn lock_complete_stamps_installed() {
        let (pool, _c) = setup_pool().await;
        let setup = Setup::new(pool.clone());
        let user_id = insert_user(&pool).await;

        let mut guard = setup.lock().await.expect("acquire lock");
        assert!(!guard.is_installed().await.expect("recheck"));
        guard
            .complete(CompleteInstall {
                installed_by: user_id,
                installed_version: "0.0.0-test".to_owned(),
                api_name: None,
                api_description: None,
            })
            .await
            .expect("complete install");

        let result = setup.is_installed().await.expect("is_installed");
        assert!(result.is_installed);
        assert_eq!(result.installed_by, Some(user_id));
        assert_eq!(result.installed_version.as_deref(), Some("0.0.0-test"));
    }

    #[tokio::test]
    async fn second_lock_sees_completed_install() {
        let (pool, _c) = setup_pool().await;
        let setup = Setup::new(pool.clone());
        let user_id = insert_user(&pool).await;

        let first = setup.lock().await.expect("first lock");
        first
            .complete(CompleteInstall {
                installed_by: user_id,
                installed_version: "0.0.0-test".to_owned(),
                api_name: None,
                api_description: None,
            })
            .await
            .expect("first complete");

        // A subsequent lock holder must observe the committed row.
        let mut second = setup.lock().await.expect("second lock");
        assert!(second.is_installed().await.expect("recheck under lock"));
    }
}
