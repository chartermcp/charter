use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "snaapi", version, about)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(clap::Args)]
pub struct GlobalArgs {
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,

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
}

#[derive(Subcommand)]
pub enum Command {
    Serve(crate::commands::ServeArgs),
}
