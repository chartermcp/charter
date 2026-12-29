//! Boot-time migration runner gated by `CHARTER_AUTO_MIGRATE`.

use std::io::{self, Write};

use laravel::container::Container;
use laravel::db::{DatabaseManager, Migrations, SchemaDumps};
use laravel::foundation::ServiceProvider;
use laravel_database::db::migrations::Migrator;
use tracing::Instrument;

use crate::config::charter::Charter;
use crate::console::error::{self, CliError, Code};

/// Runs pending migrations when the application boots, if enabled.
pub struct AutoMigrateServiceProvider;

impl ServiceProvider for AutoMigrateServiceProvider {
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        // `new` writes `.env` and starts Postgres. `version` prints the Charter version.
        // A fresh directory has nothing to migrate yet...
        if !app.config().section::<Charter>().auto_migrate || skips_auto_migrate() {
            return Ok(());
        }

        match run(app).instrument(tracing::info_span!("charter.auto_migrate")).await {
            Ok(()) => Ok(()),
            Err(error) => {
                // Boot failures never reach `error::exit`; the framework would print
                // `booting AutoMigrateServiceProvider failed: …` and always exit 1.
                // Emit the structured CLI shape here, then exit with the code's status.
                emit_boot_failure(&error);
            }
        }
    }
}

fn emit_boot_failure(error: &laravel::Error) -> ! {
    let cli = map_auto_migrate(error);
    let json = std::env::args_os().any(|arg| arg == "--json");
    let message = if json { cli.to_json_line() } else { cli.to_human() };
    // Plain stderr: `Console::terminal` is framework-internal, and the documented
    // human form has no status marker.
    let _ = writeln!(io::stderr(), "{message}");
    let _ = io::stderr().flush();
    std::process::exit(i32::from(cli.exit_code()));
}

fn map_auto_migrate(error: &laravel::Error) -> CliError {
    if let Some(cli) = error::map_db_connect(&format!("{error:#}")) {
        return cli;
    }

    CliError::new(Code::RuntimeInternal, format!("{error:#}"))
        .next_step("If you can reproduce it, please open an issue.")
}

fn skips_auto_migrate() -> bool {
    skips_auto_migrate_for(std::env::args_os())
}

fn skips_auto_migrate_for(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> bool {
    args.into_iter()
        .skip(1)
        .find(|arg| !arg.as_ref().to_string_lossy().starts_with('-'))
        .is_some_and(|arg| {
            let command = arg.as_ref();
            command == "new" || command == "version"
        })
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

#[cfg(test)]
mod tests {
    use super::skips_auto_migrate_for;

    #[test]
    fn new_skips_auto_migrate() {
        assert!(skips_auto_migrate_for(["charter", "new"]));
        assert!(skips_auto_migrate_for(["charter", "new", "/tmp/app"]));
        assert!(skips_auto_migrate_for(["charter", "--no-interaction", "new"]));
        assert!(skips_auto_migrate_for(["charter", "new", "-n"]));
        assert!(!skips_auto_migrate_for(["charter"]));
        assert!(!skips_auto_migrate_for(["charter", "serve"]));
        assert!(!skips_auto_migrate_for(["charter", "config:import", "--path", "new"]));
    }

    #[test]
    fn version_skips_auto_migrate() {
        assert!(skips_auto_migrate_for(["charter", "version"]));
        assert!(skips_auto_migrate_for(["charter", "--json", "version"]));
        assert!(skips_auto_migrate_for(["charter", "version", "--json"]));
        assert!(!skips_auto_migrate_for(["charter", "serve", "version"]));
    }
}
