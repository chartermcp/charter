use crate::output;

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter health
  charter health --connect
  charter --env-file=prod.env health --connect";

/// Check that Charter is configured to run
///
/// Verifies DATABASE_URL is set, and with --connect that the database on the
/// other end actually answers. Exits non-zero when either check fails.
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
    /// interval.
    #[arg(long)]
    connect: bool,
}

impl HealthArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;

        if !self.connect {
            return output::status(format_args!("DATABASE_URL is set"));
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            // `Postgres` rather than the bare pool from `db::connect`: `ping`
            // lives on the `Database` port, and it touches no tables, so this
            // answers before `charter migrate` has ever run.
            let database = db::Postgres::connect(&options)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

            db::Database::ping(&database)
                .await
                .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

            output::status(format_args!(
                "DATABASE_URL is set and the database answered"
            ))
        })
    }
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
}
