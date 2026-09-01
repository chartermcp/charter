use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter migrate
  charter migrate --reset --yes
  charter --env-file=prod.env migrate";

/// Apply the database schema
///
/// Creates the tables Charter needs in the database named by DATABASE_URL.
/// Safe to re-run: objects that already exist are left alone.
///
/// Charter has no incremental migrations. Existing tables are left as they
/// are, so when a release changes the shape of one, --reset rebuilds the
/// schema from scratch instead.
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
    /// This is how you move a database to a new schema, since there are no
    /// incremental migrations. Requires --yes.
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
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

            if self.reset {
                db::reset_schema(&pool, &[ledger::STATEMENTS], &[ledger::DROP_STATEMENTS])
                    .await
                    .map_err(crate::CliError::from)?;

                output::status(format_args!("Database schema reset"))?;
                return Ok(());
            }

            db::ensure_schema(&pool, &[ledger::STATEMENTS])
                .await
                .map_err(crate::CliError::from)?;

            // Status, not result: migrate produces nothing pipeable, just a
            // confirmation that the schema is in place.
            output::status(format_args!("Database schema applied"))?;
            Ok(())
        })
    }
}
