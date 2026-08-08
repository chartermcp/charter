//! The database-facing entry point for registry config.

use sqlx::PgPool;

use crate::types::Config;
use crate::{Result, export, sync};

/// Reads and writes registry config against Postgres.
///
/// This is the only door to the database side of this crate: the parsing
/// helpers ([`crate::from_yaml`], [`crate::to_yaml`], ...) stay free functions
/// because they touch no pool.
///
/// Telemetry defaults to [`otel::noop()`], so every statement is inert until a
/// composition root chains [`Store::with_telemetry`].
///
/// ```no_run
/// # async fn run(pool: sqlx::PgPool, telemetry: otel::Handle) -> Result<(), config::Error> {
/// let store = config::Store::new(pool).with_telemetry(telemetry);
/// let cfg = store.export().await?;
/// store.import(&cfg).await?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct Store {
    pool: PgPool,
    telemetry: otel::Handle,
}

impl Store {
    /// Wrap a pool with a no-op telemetry handle.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            telemetry: otel::noop(),
        }
    }

    /// Attach a telemetry handle so every statement emits a `db.{operation}`
    /// span and `charter.db.*` metrics.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: otel::Handle) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// Read the registry tables and reconstruct a [`Config`].
    ///
    /// The result is deterministic (sorted by name / role / action) so YAML
    /// diffs stay stable.
    pub async fn export(&self) -> Result<Config> {
        export::export(&self.pool, &self.telemetry).await
    }

    /// Convenience: [`Store::export`] serialized directly to a YAML string.
    pub async fn export_yaml(&self) -> Result<String> {
        export::export_yaml(&self.pool, &self.telemetry).await
    }

    /// Apply `cfg` to the database.
    ///
    /// Upserts registry rows and (for each enabled resource) creates the
    /// matching data table via `db::Manager`. Idempotent — each upsert's `DO
    /// UPDATE` is gated on a real difference, so re-running an unchanged
    /// config touches no rows and writes no ledger entries.
    ///
    /// Pruning is intentionally not done here: rows present in the database
    /// but absent from `cfg` are left alone. Use [`Store::delete_resource`] /
    /// [`Store::delete_webhook`] to remove things explicitly.
    pub async fn import(&self, cfg: &Config) -> Result<()> {
        sync::import(&self.pool, cfg, &self.telemetry).await
    }

    /// Remove a resource (cascades to its fields and permissions) and drop
    /// the underlying data table. Returns whether a row was removed.
    pub async fn delete_resource(&self, name: &str) -> Result<bool> {
        sync::delete_resource(&self.pool, name, &self.telemetry).await
    }

    /// Remove a webhook by name. Returns whether a row was removed.
    pub async fn delete_webhook(&self, name: &str) -> Result<bool> {
        sync::delete_webhook(&self.pool, name, &self.telemetry).await
    }
}
