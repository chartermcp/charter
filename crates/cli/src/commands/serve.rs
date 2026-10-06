use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

/// Usage examples and env settings appended to `serve --help`. Only the
/// settings with no flag are listed; everything else is documented inline
/// on its own flag as clap's `[env: NAME=…]` fallback.
#[cfg(not(feature = "pro"))]
const EXAMPLES: &str = "\
Examples:
  charter serve
  charter serve --port 8080
  charter serve --no-docs --no-mcp --no-llms
  charter serve --no-worker

Environment:
  DATABASE_URL                  Postgres or SQLite URL [default: sqlite:./charter.db]
  DATABASE_MAX_CONNECTIONS      Pool size [default: 10]
  CHARTER_HTTP_WORKERS          HTTP worker threads [default: available cores]
  CHARTER_STATEMENT_TIMEOUT_MS  Postgres statement_timeout in ms [default: none]";

#[cfg(feature = "pro")]
const EXAMPLES: &str = "\
Examples:
  charter serve
  charter serve --port 8080
  charter serve --no-docs --no-mcp --no-llms
  charter serve --no-console
  charter serve --no-worker

Environment:
  DATABASE_URL                  Postgres or SQLite URL [default: sqlite:./charter.db]
  DATABASE_MAX_CONNECTIONS      Pool size [default: 10]
  CHARTER_HTTP_WORKERS          HTTP worker threads [default: available cores]
  CHARTER_STATEMENT_TIMEOUT_MS  Postgres statement_timeout in ms [default: none]
  CHARTER_DISABLE_CONSOLE       Leave /console unmounted (1, true, on, yes)";

/// Run the production API server
///
/// Serves the REST API, the OpenAPI document, the docs page, the llms.txt
/// endpoints, and the MCP endpoint from a single process, backed by the
/// database named by DATABASE_URL (postgres://… or sqlite:…), read from the
/// environment or ./.env. When DATABASE_URL is unset, uses sqlite:./charter.db.
///
/// Every surface is enabled by default; the --no-* flags turn individual ones
/// off. For local work reach for `charter dev`, which enables everything and
/// prints the URLs on startup.
// One bool per `--no-*` opt-out flag; grouping them into an enum would only
// obscure the clap derive.
#[expect(clippy::struct_excessive_bools)]
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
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

    // clap's default `bool` parser rejects anything but byte-exact
    // `"true"`/`"false"`, which would abort on `CHARTER_DISABLE_DOCS=1`,
    // hence `value_parser`. Names reuse the `CHARTER_DISABLE_*` vars
    // `crates/server/src/lib.rs` already gates each router mount on.
    /// Disable the docs page
    #[arg(long, env = "CHARTER_DISABLE_DOCS", value_parser = crate::flags::truthy)]
    no_docs: bool,

    /// Disable the OpenAPI document endpoints
    #[arg(long, env = "CHARTER_DISABLE_OPENAPI", value_parser = crate::flags::truthy)]
    no_openapi: bool,

    /// Disable the /llms.txt and /llms-full.txt endpoints
    #[arg(long, env = "CHARTER_DISABLE_LLMS", value_parser = crate::flags::truthy)]
    no_llms: bool,

    /// Disable the /registry registry endpoints
    #[arg(long, env = "CHARTER_DISABLE_REGISTRY", value_parser = crate::flags::truthy)]
    no_registry: bool,

    /// Disable the /mcp MCP server endpoint
    #[arg(long, env = "CHARTER_DISABLE_MCP_SERVER", value_parser = crate::flags::truthy)]
    no_mcp: bool,

    /// Skip applying the database schema on startup
    ///
    /// By default the server applies the schema once, right after connecting,
    /// so a fresh database needs no separate `charter migrate` step. Set this
    /// for a deployment that migrates out-of-band and wants a missing table
    /// to be a hard error.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,

    /// Disable the console
    #[cfg(feature = "pro")]
    #[arg(long, env = "CHARTER_DISABLE_CONSOLE", value_parser = crate::flags::truthy)]
    no_console: bool,

    /// Disable the in-process background job worker
    ///
    /// On by default: `serve` consumes the same queues `charter work` does.
    /// Pass this when you run `charter work` as its own process so job
    /// throughput can scale independently of HTTP throughput.
    #[arg(long, env = "CHARTER_DISABLE_WORKER", value_parser = crate::flags::truthy, default_value_t = false)]
    no_worker: bool,

    /// Max in-flight jobs for the embedded worker; ignored with --no-worker
    #[arg(
        long,
        value_name = "N",
        env = "CHARTER_WORKER_CONCURRENCY",
        default_value_t = server::DEFAULT_WORKER_CONCURRENCY
    )]
    worker_concurrency: usize,
}

impl ServeArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Environment-only: a URL with credentials never lands in shell
        // history or `ps`, and the sizing knobs follow it into one place.
        let database_url = crate::settings::database_url()?;
        let max_connections =
            crate::settings::env_number("DATABASE_MAX_CONNECTIONS", |key| std::env::var(key))?
                .unwrap_or(kernel::db::DEFAULT_MAX_CONNECTIONS);
        let workers =
            crate::settings::env_number("CHARTER_HTTP_WORKERS", |key| std::env::var(key))?;
        let statement_timeout_ms: Option<u64> =
            crate::settings::env_number("CHARTER_STATEMENT_TIMEOUT_MS", |key| std::env::var(key))?;

        let mut db_options =
            kernel::db::ConnectOptions::new(database_url).with_max_connections(max_connections);
        if let Some(timeout_ms) = statement_timeout_ms {
            db_options = db_options.with_statement_timeout_ms(timeout_ms);
        }

        Server::new(
            SocketAddr::new(self.host, self.port),
            db_options,
            workers,
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: !self.no_docs,
                openapi_enabled: !self.no_openapi,
                llms_enabled: !self.no_llms,
                registry_enabled: !self.no_registry,
                mcp_enabled: !self.no_mcp,
                schema_init_enabled: !self.no_schema_init,
                worker_enabled: !self.no_worker,
                worker_concurrency: self.worker_concurrency,
                telemetry: ctx.telemetry(),
                // `serve` claims nothing about the environment: APP_ENV and
                // the bind address decide how strict startup is.
                app_env: server::AppEnv::Unspecified,
                #[cfg(feature = "pro")]
                console_enabled: !self.no_console,
            },
        )
        .run()?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    /// Catches a malformed derive under `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        crate::args::Cli::command().debug_assert();
    }

    fn serve_help() -> String {
        let mut cmd = crate::args::Cli::command();
        cmd.find_subcommand_mut("serve")
            .map_or_else(String::new, |serve| serve.render_long_help().to_string())
    }

    #[test]
    fn help_mentions_the_console_only_on_the_pro_build() {
        let help = serve_help();
        if cfg!(feature = "pro") {
            assert!(
                help.contains("--no-console"),
                "pro serve help should document --no-console"
            );
            assert!(
                help.contains("CHARTER_DISABLE_CONSOLE"),
                "pro serve help should document CHARTER_DISABLE_CONSOLE"
            );
        } else {
            assert!(
                !help.contains("--no-console"),
                "oss serve help should not document --no-console"
            );
            assert!(
                !help.contains("CHARTER_DISABLE_CONSOLE"),
                "oss serve help should not document CHARTER_DISABLE_CONSOLE"
            );
        }
    }
}
