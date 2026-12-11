use laravel::container::Container;
use laravel::db::{DatabaseManager, Migrations, SchemaDumps};
use laravel::foundation::ServiceProvider;
use laravel_database::db::migrations::Migrator;

use crate::config::charter::Charter;

/// Runs pending migrations during application boot when `CHARTER_AUTO_MIGRATE` is enabled.
pub struct AutoMigrateServiceProvider;

impl ServiceProvider for AutoMigrateServiceProvider {
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        if !app.config().section::<Charter>().auto_migrate {
            return Ok(());
        }

        let manager = app.resolve::<DatabaseManager>().await?;
        let migrations = app.resolve::<Migrations>().await?;
        let dumps = app.resolve::<SchemaDumps>().await?;
        let connection = manager.default_connection()?;
        let connection_name = connection.name().to_string();
        let base_path = app.config().app.base_path.clone();

        let migrator = Migrator {
            connection,
            migrations: &migrations,
        };

        if !migrator.has_run().await?
            && let Some(dump) = dumps.for_connection(&connection_name, &base_path)?
        {
            let path = dump.display_path(&base_path);
            tracing::info!(%path, "Loading schema dump before auto-migrate");
            migrator.load_schema(&dump).await?;
        }

        let ran = migrator
            .migrate(|name| {
                tracing::info!(migration = %name, "Auto-migrating");
            })
            .await?;

        if ran == 0 {
            tracing::debug!("No pending migrations to auto-migrate");
        } else {
            tracing::info!(ran, "Auto-migrate finished");
        }

        Ok(())
    }
}
