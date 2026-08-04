use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

/// Example invocations shown at the end of `charter dev --help`.
const EXAMPLES: &str = "\
Examples:
  charter dev
  charter dev --port 8080";

/// Run the API server in development mode
///
/// The same server as `charter serve`, preconfigured for local work: every
/// surface is enabled, the worker count is fixed, and the URLs are printed on
/// startup.
///
/// The database comes from DATABASE_URL, read from the environment or ./.env.
/// Use `charter serve` when you need to size the connection pool or the worker
/// threads from the environment, or to turn surfaces off.
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct DevArgs {
    // CHARTER_HOST and CHARTER_PORT are shared with `charter serve` on purpose:
    // --host and --port mean the same thing in both commands, so one variable
    // name serves both. Do not rename them per subcommand.
    /// Bind address
    #[arg(
        long,
        value_name = "HOST",
        env = "CHARTER_HOST",
        default_value = "0.0.0.0"
    )]
    host: IpAddr,

    /// Port
    #[arg(
        short,
        long,
        value_name = "PORT",
        env = "CHARTER_PORT",
        default_value_t = 3000
    )]
    port: u16,
}

impl DevArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = crate::settings::database_url()?;

        let server_url = format!("http://localhost:{}", self.port);

        let banner = format!(
            "  Charter v{version} (dev)\n\
             \x20   ✓ REST      {server_url}/v1\n\
             \x20   ✓ OpenAPI   {server_url}/openapi.json\n\
             \x20   ✓ Docs      {server_url}/docs\n\
             \x20   ✓ MCP       {server_url}/mcp\n\
             \x20   ✓ Console   {server_url}/console\n\
             \x20   ✓ Worker    queues: {queues}\n",
            version = env!("CARGO_PKG_VERSION"),
            queues = server::jobs::QUEUES.join(", "),
        );
        crate::output::banner(&banner)?;

        Server::new(
            SocketAddr::new(self.host, self.port),
            db::ConnectOptions::new(database_url),
            Some(4),
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: true,
                openapi_enabled: true,
                metadata_enabled: true,
                mcp_enabled: true,
                // Dev is the batteries-included path: apply the schema so a
                // fresh database just works, and run the worker in-process so
                // webhooks and CSV imports actually fire without a second
                // terminal running `charter work`.
                schema_init_enabled: true,
                worker_enabled: true,
                worker_concurrency: server::DEFAULT_WORKER_CONCURRENCY,
                telemetry: ctx.telemetry(),
            },
        )
        .run()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    #[test]
    fn the_derive_is_well_formed() {
        <DevArgs as clap::Args>::augment_args(clap::Command::new("dev")).debug_assert();
    }
}
