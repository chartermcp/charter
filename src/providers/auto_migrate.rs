//! Boot-time migration runner gated by `CHARTER_AUTO_MIGRATE`.

use laravel::container::Container;
use laravel::db::{DatabaseManager, Migrations, SchemaDumps};
use laravel::foundation::ServiceProvider;
use laravel_database::db::migrations::Migrator;
use tracing::Instrument;

use crate::config::charter::Charter;

/// Runs pending migrations when the application boots, if enabled.
pub struct AutoMigrateServiceProvider;

impl ServiceProvider for AutoMigrateServiceProvider {
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        if !app.config().section::<Charter>().auto_migrate {
            return Ok(());
        }

        run(app)
            .instrument(tracing::info_span!("charter.auto_migrate"))
            .await
    }
}

async fn run(app: &Container) -> laravel::Result<()> {
    let manager = app.resolve::<DatabaseManager>().await?;
    let migrations = app.resolve::<Migrations>().await?;
    let dumps = app.resolve::<SchemaDumps>().await?;
    let base_path = &app.config().app.base_path;

    let migrator = Migrator {
        connection: manager.default_connection()?,
        migrations: &migrations,
    };

    if !migrator.has_run().await?
        && let Some(dump) = dumps.for_connection(migrator.connection.name(), base_path)?
    {
        tracing::info!(
            path = %dump.display_path(base_path),
            "loading schema dump before auto-migrate"
        );
        migrator.load_schema(&dump).await?;
    }

    let ran = migrator
        .migrate(|name| {
            tracing::info!(migration = %name, "auto-migrating");
        })
        .await?;

    if ran == 0 {
        tracing::debug!("no pending migrations");
    } else {
        tracing::info!(ran, "auto-migrate finished");
    }

    Ok(())
}
