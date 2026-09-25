//! The database-facing entry point for registry config.

use crate::db::Pool;

use crate::registry_config::types::Config;
use crate::registry_config::{ImportReport, PruneReport, Result, export, sync};

/// Reads and writes registry config against Postgres or SQLite. The only part
/// of this crate that touches a database; parsing is all free functions.
///
/// Telemetry does nothing until [`Store::with_telemetry`] supplies a handle.
///
/// ```no_run
/// # async fn run(pool: crate::db::Pool, telemetry: otel::Handle) -> Result<(), config::Error> {
/// let store = config::Store::new(pool).with_telemetry(telemetry);
/// let cfg = store.export().await?;
/// store.import(&cfg).await?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct Store {
    pool: Pool,
    telemetry: otel::Handle,
}

impl Store {
    /// Wrap a pool with a no-op telemetry handle.
    #[must_use]
    pub fn new(pool: Pool) -> Self {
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

    /// Applies `cfg` to the database: upserts registry rows and creates a data
    /// table for each enabled resource. Idempotent — re-running an unchanged
    /// config writes nothing. Rows in the database but missing from `cfg` are
    /// left alone; use [`Store::prune`] (or [`Store::delete_resource`] /
    /// [`Store::delete_webhook`]) to remove them explicitly.
    pub async fn import(&self, cfg: &Config) -> Result<ImportReport> {
        sync::import(&self.pool, cfg, &self.telemetry).await
    }

    /// Delete resources, bindings, permissions, and webhooks present in the
    /// database but missing from `cfg`. Deleting a resource also drops its
    /// data table (and cascades its bindings and permissions). Field
    /// *definitions* are never pruned — remove those via `charter fields
    /// delete` once nothing binds them.
    pub async fn prune(&self, cfg: &Config) -> Result<PruneReport> {
        sync::prune(&self.pool, cfg, &self.telemetry).await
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
