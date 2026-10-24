//! The database-facing entry point for registry config.

use crate::db::Pool;

use crate::registry_config::types::Config;
use crate::registry_config::{ImportReport, PruneReport, ReconcileReport, Result, export, sync};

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

    /// Make the database match `cfg`: upsert, then delete resources, bindings,
    /// permissions, webhooks, and field definitions the file does not name.
    ///
    /// Deleting a resource drops its data table. A binding or permission that
    /// names something the file does not declare fails before any write. A
    /// field definition that is still bound after that fails instead of being
    /// deleted out from under the binding.
    ///
    /// # Errors
    ///
    /// The same errors as [`Store::import`] and [`Store::prune`], plus
    /// [`crate::registry_config::Error::UndeclaredReferences`] and
    /// [`crate::registry_config::Error::FieldStillBound`].
    pub async fn reconcile(&self, cfg: &Config) -> Result<ReconcileReport> {
        sync::reconcile(&self.pool, cfg, &self.telemetry).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{ConnectOptions, connect, migrate};
    use crate::registry_config::from_yaml;

    const POSTS_WITH_BODY: &str = r"
resources:
  - name: posts
    fields:
      - field: title
      - field: body
fields:
  - name: body
    type: text
  - name: title
    type: string
";

    const POSTS_TITLE_ONLY: &str = r"
resources:
  - name: posts
    fields:
      - field: title
fields:
  - name: title
    type: string
";

    const BINDS_MISSING_FIELD: &str = r"
resources:
  - name: posts
    fields:
      - field: bio
fields:
  - name: title
    type: string
";

    async fn memory_store() -> Store {
        let options = ConnectOptions::new("sqlite::memory:").with_max_connections(1);
        let pool = connect(&options).await.expect("sqlite memory");
        migrate(&pool).await.expect("migrate");
        Store::new(pool)
    }

    fn field_names(cfg: &Config) -> Vec<&str> {
        cfg.fields.iter().map(|field| field.name.as_str()).collect()
    }

    #[tokio::test]
    async fn an_imported_field_survives_export() {
        let store = memory_store().await;
        let cfg = from_yaml(POSTS_WITH_BODY).expect("parse");
        store.import(&cfg).await.expect("import");

        let exported = store.export().await.expect("export");
        assert_eq!(field_names(&exported), ["body", "title"]);
        assert_eq!(exported.resources.len(), 1);
        assert_eq!(exported.resources[0].name, "posts");
    }

    #[tokio::test]
    async fn reconcile_drops_a_field_definition_the_file_removed() {
        let store = memory_store().await;
        let cfg = from_yaml(POSTS_WITH_BODY).expect("parse");
        store.import(&cfg).await.expect("import");

        let next = from_yaml(POSTS_TITLE_ONLY).expect("parse");
        let report = store.reconcile(&next).await.expect("reconcile");
        assert_eq!(report.fields_removed, 1);
        assert_eq!(report.prune.bindings, 1);

        let exported = store.export().await.expect("export");
        assert_eq!(field_names(&exported), ["title"]);
        assert_eq!(
            exported.resources[0]
                .fields
                .iter()
                .map(|binding| binding.field.as_str())
                .collect::<Vec<_>>(),
            ["title"]
        );
    }

    #[tokio::test]
    async fn reconcile_refuses_a_binding_to_a_missing_field_without_writing() {
        let store = memory_store().await;
        let cfg = from_yaml(POSTS_TITLE_ONLY).expect("parse");
        store.import(&cfg).await.expect("import");
        let before = store.export().await.expect("export");

        let broken = from_yaml(BINDS_MISSING_FIELD).expect("parse");
        let err = store
            .reconcile(&broken)
            .await
            .expect_err("bio is not declared");
        assert!(
            matches!(err, crate::registry_config::Error::UndeclaredReferences(_)),
            "{err}"
        );

        let after = store.export().await.expect("export");
        assert_eq!(after, before);
    }
}
