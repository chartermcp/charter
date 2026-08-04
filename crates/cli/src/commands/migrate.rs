use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter migrate
  charter --env-file=prod.env migrate";

/// Apply the database schema
///
/// Creates the tables Charter needs in the database named by DATABASE_URL.
/// Safe to re-run: objects that already exist are left alone.
///
/// This applies the schema only. Resource, field, permission, and webhook
/// definitions are loaded separately with `charter import`.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct MigrateArgs;

impl MigrateArgs {
    // `&self` is unused because `MigrateArgs` has no fields, but every
    // subcommand is dispatched as `args.run(&ctx)` — making this one an
    // associated function would break that uniformity for no gain.
    #[allow(clippy::unused_self)]
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

            db::ensure_schema(&pool, &[ledger::STATEMENTS])
                .await
                .map_err(std::io::Error::other)?;

            // Status, not result: migrate produces nothing pipeable, just a
            // confirmation that the schema is in place.
            output::status(format_args!("Database schema initialized"))?;

            Ok(())
        })
    }
}
