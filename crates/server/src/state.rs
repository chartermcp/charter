//! Handler-facing application state: the shared [`db::Database`] port.

use std::sync::Arc;

use db::Database;

/// Shared state handed to axum handlers/middleware via `State<AppState>`.
#[derive(Clone)]
pub struct AppState {
    db: Arc<dyn Database>,
}

impl AppState {
    /// Construct directly from a `Database` implementation — used for test
    /// injection (e.g. a fake `Database`).
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Construct from an explicit connection URL — what `charter serve` passes
    /// from `--db` (which falls back to `DATABASE_URL` through clap).
    pub async fn from_url(url: &str) -> db::DatabaseResult<Self> {
        let db = db::Postgres::from_url(url).await?;
        Ok(Self { db: Arc::new(db) })
    }

    /// Construct from explicit [`db::ConnectOptions`], for callers that need to
    /// size the pool.
    pub async fn connect(options: &db::ConnectOptions) -> db::DatabaseResult<Self> {
        let db = db::Postgres::connect(options).await?;
        Ok(Self { db: Arc::new(db) })
    }

    /// Accessor used by handlers/middleware to reach the database port.
    pub fn db(&self) -> Arc<dyn Database> {
        Arc::clone(&self.db)
    }
}
