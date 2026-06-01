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

use chrono::NaiveDate;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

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
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::postgres::PgPoolOptions;
    use testcontainers::ImageExt;
    use testcontainers::runners::AsyncRunner;
    use testcontainers_modules::postgres::Postgres;

    use super::Setup;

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
}
