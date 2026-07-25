use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::{DevArgs, ExportArgs, ImportArgs, InitArgs, ServeArgs};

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
    #[arg(long, value_name = "PATH", global = true)]
    pub env_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Serve(ServeArgs),
    Dev(DevArgs),
    Init(InitArgs),
    Import(ImportArgs),
    Export(ExportArgs),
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
