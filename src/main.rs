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

mod env;
mod export;
mod import;
mod init;
mod serve;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

pub type CliError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Parser)]
#[command(name = "snaapi", version, about = "snaapi CLI")]
struct Cli {
    /// Load env vars from this file (skips the .env consent prompt)
    #[arg(long, value_name = "PATH", global = true)]
    env_file: Option<PathBuf>,

    /// Auto-approve filesystem read prompts (e.g. loading .env without asking)
    #[arg(long, global = true)]
    allow_read: bool,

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
    },
}

#[tokio::main]
async fn main() -> Result<(), CliError> {
    let cli = Cli::parse();
    let env_file = cli.env_file.as_deref();
    let allow_read = cli.allow_read;

    match cli.command {
        Command::Init => init::run().map_err(Into::into),
        Command::Import { file } => {
            env::ensure(env_file, allow_read, &["DATABASE_URL"])?;
            import::run(&file).await
        }
        Command::Export { output } => {
            env::ensure(env_file, allow_read, &["DATABASE_URL"])?;
            export::run(output).await
        }
        Command::Serve { addr, start } => {
            env::ensure(env_file, allow_read, &["DATABASE_URL"])?;
            serve::run(&addr, start).await.map_err(Into::into)
        }
    }
}
