use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

/// Usage examples and the environment settings appended to the end of
/// `serve --help`.
///
/// This block covers only the settings that have no flag — the three listed
/// below. Everything else is documented inline on its own flag, where clap
/// renders the fallback as `[env: NAME=…]`.
const EXAMPLES: &str = "\
Examples:
  charter serve
  charter serve --port 8080
  charter serve --no-docs --no-mcp
  charter serve --no-worker

Environment:
  DATABASE_URL              Postgres connection URL (required)
  DATABASE_MAX_CONNECTIONS  Pool size [default: 10]
  CHARTER_HTTP_WORKERS      HTTP worker threads [default: available cores]";

/// Run the production API server
///
/// Serves the REST API, the OpenAPI document, the docs page, and the MCP
/// endpoint from a single process, backed by the Postgres database named by
/// DATABASE_URL, read from the environment or ./.env.
///
/// Every surface is enabled by default; the --no-* flags turn individual ones
/// off. For local work reach for `charter dev`, which enables everything and
/// prints the URLs on startup.
// One bool per `--no-*` opt-out flag; grouping them into an enum would only
// obscure the clap derive.
#[allow(clippy::struct_excessive_bools)]
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ServeArgs {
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

    // `value_parser` is mandatory on these four. clap runs env values through
    // the argument's value parser, and the default parser for a `bool` field is
    // `BoolValueParser`, which accepts only the byte-exact strings `"true"` and
    // `"false"` — so `CHARTER_DISABLE_DOCS=1`, or a bare `KEY=` line from a
    // `.env` file, would abort the process during argument parsing.
    // `flags::truthy` accepts the same `1/true/on/yes` spellings the rest of the
    // codebase uses.
    //
    // The names reuse the existing `CHARTER_DISABLE_*` variables rather than
    // minting new ones. `crates/server/src/lib.rs` independently gates each
    // router mount with `self.options.x_enabled && !x_disabled_from_env()`, so
    // pointing the flag at the same variable gives one name per concept instead
    // of two: the server's own check becomes redundant rather than conflicting,
    // and `charter dev` — which has no `--no-*` flags — keeps its env opt-outs
    // through that server-side path.
    /// Disable the docs page
    #[arg(long, env = "CHARTER_DISABLE_DOCS", value_parser = crate::flags::truthy)]
    no_docs: bool,

    /// Disable the OpenAPI document endpoints
    #[arg(long, env = "CHARTER_DISABLE_OPENAPI", value_parser = crate::flags::truthy)]
    no_openapi: bool,

    /// Disable the /v1/metadata registry endpoints
    #[arg(long, env = "CHARTER_DISABLE_METADATA", value_parser = crate::flags::truthy)]
    no_metadata: bool,

    /// Disable the /mcp MCP server endpoint
    #[arg(long, env = "CHARTER_DISABLE_MCP_SERVER", value_parser = crate::flags::truthy)]
    no_mcp: bool,

    /// Skip applying the database schema on startup
    ///
    /// By default the server applies the schema once, right after connecting,
    /// so a fresh database needs no separate `charter migrate` step. Set this
    /// for a deployment that migrates out-of-band and wants a missing table to
    /// be a hard error rather than something a restart silently creates.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,

    /// Run a background job worker alongside the HTTP server
    ///
    /// Consumes the same queues `charter work` does. On by default: running
    /// `charter work` as its own process lets job throughput scale
    /// independently of HTTP throughput. Turn it on for a single-process
    /// deployment, where nothing else would ever claim a queued job.
    #[arg(long, env = "CHARTER_DISABLE_WORKER", value_parser = crate::flags::truthy, default_value_t = false)]
    no_worker: bool,

    /// Max in-flight jobs for the embedded worker; only used with --worker
    #[arg(
        long,
        value_name = "N",
        env = "CHARTER_WORKER_CONCURRENCY",
        default_value_t = server::DEFAULT_WORKER_CONCURRENCY
    )]
    worker_concurrency: usize,
}

impl ServeArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> std::io::Result<()> {
        // Connection and sizing settings are environment-only. A URL with
        // credentials in it never lands in shell history or `ps`, and the two
        // sizing knobs follow it so deployment config lives in one place —
        // which is `crate::settings`, where all three of these now come from.
        let database_url = crate::settings::database_url()?;
        let max_connections = crate::settings::env_number("DATABASE_MAX_CONNECTIONS")?
            .unwrap_or(db::DEFAULT_MAX_CONNECTIONS);
        let workers = crate::settings::env_number("CHARTER_HTTP_WORKERS")?;

        Server::new(
            SocketAddr::new(self.host, self.port),
            db::ConnectOptions::new(database_url).with_max_connections(max_connections),
            workers,
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: !self.no_docs,
                openapi_enabled: !self.no_openapi,
                metadata_enabled: !self.no_metadata,
                mcp_enabled: !self.no_mcp,
                schema_init_enabled: !self.no_schema_init,
                worker_enabled: !self.no_worker,
                worker_concurrency: self.worker_concurrency,
                telemetry: ctx.telemetry(),
            },
        )
        .run()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use clap::CommandFactory;

    /// A `value_parser` whose output type disagrees with `ArgAction::SetTrue` is
    /// a debug-assert failure, so this catches a malformed derive under
    /// `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        crate::args::Cli::command().debug_assert();
    }
}
