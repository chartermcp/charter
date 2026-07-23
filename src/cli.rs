use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::ServeArgs;

#[derive(Parser)]
#[command(name = "charter", version, about)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(clap::Args)]
pub(crate) struct GlobalArgs {
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Load env vars from this file (e.g. --env-file=.env)
    // Consumed by `peek_env_file()` before `Cli::parse()` runs (so the file can
    // feed clap's `env = ...` fallbacks); kept here so clap accepts the flag and
    // documents it in `--help`.
    #[allow(dead_code)]
    #[arg(long, value_name = "PATH", global = true)]
    env_file: Option<PathBuf>,

    /// API endpoint that client subcommands talk to (e.g. listing webhooks,
    /// roles). Falls back to `$CHARTER_ENDPOINT`, then to <http://localhost:3000>.
    #[arg(
        long,
        value_name = "URL",
        env = "CHARTER_ENDPOINT",
        default_value = "http://localhost:3000",
        global = true
    )]
    endpoint: String,

    /// Api Key to use for authentication
    #[arg(long, value_name = "KEY", env = "CHARTER_API_KEY", global = true)]
    api_key: Option<String>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Serve(ServeArgs),
}

/// Scan the raw arguments for `--env-file <path>` / `--env-file=<path>` before
/// the full clap parse, so its values can be loaded into the environment in time
/// to feed clap's `env = ...` fallbacks. `global = true` means the flag may
/// appear before or after the subcommand, so we scan the whole argument list.
pub(crate) fn peek_env_file() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--env-file" {
            return args.next().map(PathBuf::from);
        }
        if let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--env-file=")) {
            return Some(PathBuf::from(value));
        }
    }
    None
}
