//! The database-facing entry point for registry config.

use crate::db::Pool;

use crate::registry_config::types::Config;
use crate::registry_config::{ImportReport, PruneReport, ReconcileReport, Result, export, sync};

/// Reads and writes registry config against Postgres. The only part
/// of this crate that touches a database; parsing is all free functions.
///
/// Telemetry does nothing until [`Store::with_telemetry`] supplies a handle.
///
/// ```no_run
/// # async fn run(pool: database::db::Pool, telemetry: otel::Handle) -> Result<(), database::registry_config::Error> {
/// let store = database::registry_config::Store::new(pool).with_telemetry(telemetry);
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
    /// The result is deterministic (sorted by name / role / action) so repeated
    /// exports of an unchanged registry match.
    pub async fn export(&self) -> Result<Config> {
        export::export(&self.pool, &self.telemetry).await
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
    use crate::Pool;
    use crate::registry_config::from_toml;

    const POSTS_WITH_BODY: &str = r#"
[[resources]]
name = "posts"
fields = [{ field = "title" }, { field = "body" }]

[[fields]]
name = "body"
type = "text"

[[fields]]
name = "title"
type = "string"
"#;

    const POSTS_TITLE_ONLY: &str = r#"
[[resources]]
name = "posts"
fields = [{ field = "title" }]

[[fields]]
name = "title"
type = "string"
"#;

    const BINDS_MISSING_FIELD: &str = r#"
[[resources]]
name = "posts"
fields = [{ field = "bio" }]

[[fields]]
name = "title"
type = "string"
"#;

    async fn postgres_store() -> Option<(crate::db::testing::PrivateDatabase, Store)> {
        let url = crate::db::testing::configured_database_url()?;
        let private = crate::db::testing::connect_private(&url, 5)
            .await
            .expect("private database");
        let store = Store::new(Pool::new(private.pool().clone()));
        Some((private, store))
    }

    fn field_names(cfg: &Config) -> Vec<&str> {
        cfg.fields.iter().map(|field| field.name.as_str()).collect()
    }

    #[tokio::test]
    async fn an_imported_field_survives_export() {
        let Some((_guard, store)) = postgres_store().await else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let cfg = from_toml(POSTS_WITH_BODY).expect("parse");
        store.import(&cfg).await.expect("import");

        let exported = store.export().await.expect("export");
        assert_eq!(field_names(&exported), ["body", "title"]);
        assert_eq!(exported.resources.len(), 1);
        assert_eq!(exported.resources[0].name, "posts");
    }

    #[tokio::test]
    async fn reconcile_drops_a_field_definition_the_file_removed() {
        let Some((_guard, store)) = postgres_store().await else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let cfg = from_toml(POSTS_WITH_BODY).expect("parse");
        store.import(&cfg).await.expect("import");

        let next = from_toml(POSTS_TITLE_ONLY).expect("parse");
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
        let Some((_guard, store)) = postgres_store().await else {
            eprintln!("skipping: TEST_DATABASE_URL not set");
            return;
        };
        let cfg = from_toml(POSTS_TITLE_ONLY).expect("parse");
        store.import(&cfg).await.expect("import");
        let before = store.export().await.expect("export");

        let broken = from_toml(BINDS_MISSING_FIELD).expect("parse");
        let err = store.reconcile(&broken).await.expect_err("bio is not declared");
        assert!(
            matches!(err, crate::registry_config::Error::UndeclaredReferences(_)),
            "{err}"
        );

        let after = store.export().await.expect("export");
        assert_eq!(after, before);
    }
}
