use std::time::Duration;

use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter health
  charter health --connect
  charter health --connect --migrations
  charter --env-file=prod.env health --connect";

/// A probe should fail fast rather than wait out sqlx's 30-second default.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Check that Charter is configured to run
///
/// Reports the effective database target (from DATABASE_URL, or the SQLite
/// default when unset), with --connect that the database on the other end
/// actually answers, and with --migrations that the schema is up to date.
/// Exits non-zero when the connection check fails.
///
/// This is what the container image's HEALTHCHECK runs: the distroless image
/// has no shell or curl, so the binary has to probe on its own behalf.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct HealthArgs {
    /// Also open a connection and ping the database
    ///
    /// Turns the check from "configured" into "reachable". Costs a connection
    /// and a round trip, so it is opt-in for probes that run on a short
    /// interval. Gives up after five seconds.
    #[arg(long)]
    connect: bool,

    /// Also report whether every schema migration has been applied
    ///
    /// Implies --connect. Pending migrations are reported but do not fail
    /// the check; a migration that failed partway does.
    #[arg(long)]
    migrations: bool,
}

impl HealthArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;
        let label = crate::settings::connection_label(&database_url);

        if !self.connect && !self.migrations {
            return output::status(format_args!("database: {label}"));
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = kernel::db::ConnectOptions::new(database_url)
                .with_max_connections(1)
                .with_connect_timeout(CONNECT_TIMEOUT);
            // `database_for_pool` rather than a dialect-specific backend:
            // `ping` lives on the `Database` port, and it touches no tables,
            // so this answers before `charter migrate` has ever run.
            let pool = kernel::db::connect(&options).await.map_err(|e| {
                crate::settings::connect_failed_with_detail(&options.url, e.to_string())
            })?;
            let database = kernel::db::database_for_pool(&pool, otel::noop());

            kernel::db::Database::ping(database.as_ref())
                .await
                .map_err(|e| connect_failed(&options.url, &e))?;

            output::status(format_args!("database: {label} answered"))?;

            if self.migrations {
                let status = kernel::db::migration_status(&pool)
                    .await
                    .map_err(crate::CliError::from)?;
                report_migrations(&status)?;
            }

            Ok(())
        })
    }
}

/// sqlx describes a connect timeout in pool terms; name the timeout instead.
fn connect_failed(url: &str, err: &kernel::db::DatabaseError) -> crate::CliError {
    let detail = if err.is_connect_timeout() {
        format!("no connection within {} seconds", CONNECT_TIMEOUT.as_secs())
    } else {
        err.to_string()
    };
    crate::settings::connect_failed_with_detail(url, detail)
}

fn report_migrations(status: &kernel::db::MigrationStatus) -> crate::Result<()> {
    if let Some(version) = status.dirty {
        return Err(crate::CliError::new(
            crate::Code::DbMigrationFailed,
            format!("migration {version} failed partway and was not rolled back"),
        )
        .with_step(format!(
            "Undo what migration {version} changed, then remove its row from `{}`.",
            kernel::db::MIGRATOR.table_name
        ))
        .with_step("Run `charter migrate` to apply it again."));
    }

    let applied = status.applied.len();
    let total = applied + status.pending.len();
    if status.is_current() {
        return output::status(format_args!(
            "Database schema is up to date ({applied} of {total} migrations applied)"
        ));
    }

    output::status(format_args!(
        "Database schema is behind: {applied} of {total} migrations applied, {} pending",
        status.pending.len()
    ))?;
    output::status(format_args!("Run `charter migrate` to apply them."))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Standalone parser to exercise flag defaults without the whole `charter`
    /// command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyHealth {
        #[command(flatten)]
        args: HealthArgs,
    }

    fn parse(argv: &[&str]) -> HealthArgs {
        OnlyHealth::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <HealthArgs as clap::Args>::augment_args(clap::Command::new("health")).debug_assert();
    }

    /// The container image's HEALTHCHECK invokes this by name, and distroless
    /// has no shell to report an unknown subcommand — a `health` that isn't
    /// routed shows up only as a container that never turns healthy.
    #[test]
    fn health_is_routed_from_the_real_command_tree() {
        let cli = crate::args::Cli::try_parse_from(["charter", "health"]).expect("parse");

        assert!(matches!(cli.command, crate::args::Command::Health(_)));
    }

    #[test]
    fn the_connection_check_is_opt_in() {
        assert!(!parse(&["health"]).connect);
        assert!(parse(&["health", "--connect"]).connect);
    }

    #[test]
    fn the_migration_check_is_opt_in() {
        assert!(!parse(&["health"]).migrations);
        assert!(parse(&["health", "--migrations"]).migrations);
    }

    #[test]
    fn a_connect_failure_keeps_the_driver_detail_and_drops_the_self_referential_step() {
        let err = connect_failed(
            "postgres://u:p@db.internal/charter",
            &kernel::db::DatabaseError::Internal("connection refused".to_owned()),
        );

        assert_eq!(err.code(), crate::Code::DbConnectFailed);
        assert_eq!(err.detail(), Some("connection refused"));
        assert!(
            !err.render_human().contains("charter health"),
            "{}",
            err.render_human()
        );
    }

    #[test]
    fn a_dirty_migration_is_a_migration_failed_error() {
        let status = kernel::db::MigrationStatus {
            applied: vec![1, 2],
            pending: vec![3],
            dirty: Some(2),
        };

        let err = report_migrations(&status).unwrap_err();

        assert_eq!(err.code(), crate::Code::DbMigrationFailed);
        assert!(err.to_string().contains("migration 2"), "{err}");
    }

    #[test]
    fn pending_migrations_do_not_fail_the_check() {
        let status = kernel::db::MigrationStatus {
            applied: vec![1],
            pending: vec![2, 3],
            dirty: None,
        };

        assert!(report_migrations(&status).is_ok());
    }
}
