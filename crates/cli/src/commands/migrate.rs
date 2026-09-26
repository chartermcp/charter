use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter migrate
  charter migrate --reset --yes
  charter --env-file=prod.env migrate";

/// Apply the database schema
///
/// Applies any pending schema migrations to the database named by
/// DATABASE_URL (or sqlite:./charter.db when unset), tracked in the
/// metadata_migrations table. Safe to re-run: already-applied migrations are
/// skipped.
///
/// --reset is only for starting over: it drops every Charter-managed table
/// and rebuilds the schema from scratch, destroying all data in them.
///
/// This applies the schema only. Resource, field, permission, and webhook
/// definitions are loaded separately with `charter import config`.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct MigrateArgs {
    /// Drop every Charter-managed table, then recreate the schema
    ///
    /// DESTRUCTIVE: all data in Charter-managed tables is permanently lost.
    /// This is for starting over, not for applying schema changes — the
    /// normal `charter migrate` already does that incrementally. Requires
    /// --yes.
    #[arg(long)]
    reset: bool,

    /// Confirm a destructive --reset without prompting
    #[arg(long)]
    yes: bool,
}

impl MigrateArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> crate::Result<()> {
        if self.reset && !self.yes {
            return Err(crate::CliError::new(
                crate::Code::ArgsConfirmationRequired,
                "`--reset` drops every Charter-managed table and all data in them",
            )
            .with_step("Re-run with `--yes` to confirm."));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = kernel::ConnectOptions::new(database_url);

            if self.reset {
                let pool = kernel::connect(&options)
                    .await
                    .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
                kernel::db::reset_schema(&pool)
                    .await
                    .map_err(crate::CliError::from)?;

                output::status(format_args!("Database schema reset"))?;
                return Ok(());
            }

            let url = options.url.clone();
            kernel::Kernel::boot(options)
                .await
                .map_err(|e| crate::settings::connect_failed(&url, e))?;

            // Status, not result: migrate produces nothing pipeable, just a
            // confirmation that the schema is in place.
            output::status(format_args!("Database migrations applied"))?;
            Ok(())
        })
    }
}
