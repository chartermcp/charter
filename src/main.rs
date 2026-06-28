// The snaapi binary is a CLI: subcommands print directly to stdout/stderr (not
// tracing) because the output is for the user at the terminal, not log
// aggregators.
#![allow(clippy::print_stdout, clippy::print_stderr, clippy::disallowed_macros)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::str_to_string,
    )
)]

mod dev;
mod env;
mod export;
mod health;
mod import;
mod init;
mod jobs;
mod resource;
mod serve;
mod work;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

pub type CliError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Parser)]
#[command(name = "snaapi", version, about = "snaapi CLI")]
struct Cli {
    /// Load env vars from this file (e.g. --env-file=.env)
    #[arg(long, value_name = "PATH", global = true)]
    env_file: Option<PathBuf>,

    /// API endpoint that client subcommands talk to (e.g. listing webhooks,
    /// roles). Falls back to `$SNAAPI_ENDPOINT`, then to <http://localhost:3000>.
    #[arg(
        long,
        value_name = "URL",
        env = "SNAAPI_ENDPOINT",
        default_value = "http://localhost:3000",
        global = true
    )]
    endpoint: String,

    /// Api Key to use for authentication
    #[arg(long, value_name = "KEY", env = "SNAAPI_API_KEY", global = true)]
    api_key: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Initialize a new snaapi project in the current directory
    Init,
    /// Import a YAML config and create the matching tables
    Import {
        /// Path to the config YAML file
        file: PathBuf,
    },
    /// Export the current registry to YAML
    Export {
        /// Output file path (defaults to config-<timestamp>.yaml)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run the HTTP server
    Serve {
        /// Address to bind to
        #[arg(short, long, default_value = "0.0.0.0:3000")]
        addr: String,
        /// Start the compose.yaml database before serving
        #[arg(long)]
        start: bool,
        /// Static token accepted by `POST /v1/metadata/setup` to bootstrap the
        /// first admin when no management console is configured. If omitted and
        /// the instance isn't installed yet, a one-time token is generated and
        /// printed at startup.
        #[arg(long, value_name = "TOKEN", env = "SNAAPI_SETUP_TOKEN")]
        setup_token: Option<String>,
    },
    /// Run a background-job worker that pulls from `queue_jobs`
    Work {
        /// Queues to pull from (repeat the flag for multiple)
        #[arg(short, long, default_values = ["default", "imports"])]
        queue: Vec<String>,
        /// Maximum number of jobs to run concurrently
        #[arg(short, long, default_value_t = 4)]
        concurrency: usize,
    },
    /// Manage resources via the API (uses --endpoint / --api-key)
    Resource {
        #[command(subcommand)]
        command: resource::ResourceCommand,
    },
    /// Probe a running server's health endpoint (used by the container HEALTHCHECK)
    Health {
        /// Check readiness (`/readyz`, includes a database ping) instead of
        /// liveness (`/healthz`)
        #[arg(long)]
        ready: bool,
    },
    Dev {
        /// Address to bind to
        #[arg(short, long, default_value = "127.0.0.1:3000")]
        addr: String,
        /// Start the server after setup
        #[arg(long)]
        start: bool,
        /// Setup token for the server
        #[arg(long)]
        setup_token: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<(), CliError> {
    let cli = Cli::parse();
    let env_file = cli.env_file.as_deref();

    match cli.command {
        Command::Init => init::run().map_err(Into::into),
        Command::Import { file } => {
            env::ensure(env_file, &["DATABASE_URL"])?;
            import::run(&file).await
        }
        Command::Export { output } => {
            env::ensure(env_file, &["DATABASE_URL"])?;
            export::run(output).await
        }
        Command::Serve {
            addr,
            start,
            setup_token,
        } => {
            env::ensure(env_file, &["DATABASE_URL"])?;
            serve::run(&addr, start, setup_token)
                .await
                .map_err(Into::into)
        }
        Command::Work { queue, concurrency } => {
            env::ensure(env_file, &["DATABASE_URL"])?;
            work::run(queue, concurrency).await.map_err(Into::into)
        }
        // A pure HTTP client: it talks to a running server via --endpoint /
        // --api-key and never touches the database, so no DATABASE_URL gate.
        Command::Resource { command } => {
            resource::run(command, &cli.endpoint, cli.api_key.as_deref()).await
        }
        // Also a pure HTTP client (hits the server's own /healthz|/readyz over
        // --endpoint), so no DATABASE_URL gate.
        Command::Health { ready } => health::run(&cli.endpoint, ready).await,
        // Development mode: starts a local server with a setup token and database connection.
        Command::Dev {
            addr,
            start,
            setup_token,
        } => {
            env::ensure(env_file, &["DATABASE_URL"])?;

            dev::run(&addr, start, setup_token)
                .await
                .map_err(Into::into)
        }
    }
}
