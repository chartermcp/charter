use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::{
    DevArgs, ExportArgs, ImportArgs, InitArgs, McpArgs, MigrateArgs, ServeArgs, WorkArgs,
};

#[derive(Parser)]
#[command(
    name = "charter",
    version,
    about = "\nOpen source API engine
Easily turn structured data into production-ready MCP servers and REST APIs."
)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(clap::Args)]
pub(crate) struct GlobalArgs {
    /// Increase logging detail; repeat for more
    // The `value_parser` is load-bearing, not decoration. clap feeds values it
    // sourced from `env = ...` through the argument's value parser, and the
    // derive's default parser for an `ArgAction::Count` field is a ranged `u8`
    // parser that rejects the empty string — so a bare `CHARTER_VERBOSE=` line
    // in a `.env` file would abort startup. `flags::level` reads empty as 0.
    //
    // Note the asymmetry between the two sources, which is clap's and not ours:
    // on the command line the flag increments (`-vv` is level 2), while from the
    // environment the value is set absolutely (`CHARTER_VERBOSE=2` is level 2).
    #[arg(
        short,
        long,
        global = true,
        env = "CHARTER_VERBOSE",
        action = clap::ArgAction::Count,
        value_parser = crate::flags::level
    )]
    pub verbose: u8,

    /// Load env vars from this file [default: ./.env when present]
    // Consumed by `peek_env_file()` before `Cli::parse()` runs (so the file can
    // feed clap's `env = ...` fallbacks); kept here so clap accepts the flag and
    // documents it in `--help`. Deliberately no clap `default_value`: the field
    // is never read, and a default would claim `.env` was loaded even when the
    // file doesn't exist.
    //
    // The `env = ...` below stands in the same relationship to the code: clap's
    // resolution of `CHARTER_ENV_FILE` is never consulted either, because
    // `peek_env_file()` reads that variable itself, before the parse. Declaring
    // it is still correct — the precedence clap would apply (flag, then
    // variable) is exactly the precedence `peek_env_file()` implements, and the
    // attribute is what makes `--help` document the variable the way it does
    // for every other flag.
    #[arg(long, value_name = "PATH", global = true, env = "CHARTER_ENV_FILE")]
    pub env_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Serve(ServeArgs),
    Dev(DevArgs),
    Work(WorkArgs),
    Migrate(MigrateArgs),
    Import(ImportArgs),
    Init(InitArgs),
    Export(ExportArgs),
    Mcp(McpArgs),
}

/// Resolve the env file to load, before the full clap parse.
///
/// The precedence is the one clap applies to every other flag: `--env-file` on
/// the command line first, then `CHARTER_ENV_FILE`, then — back in the binary's
/// `env::init` — `./.env` when it exists.
///
/// This is the one flag that cannot ride clap's `env = ...` machinery, so both
/// steps are hand-rolled. The binary has to load the file into the process
/// environment *before* [`crate::run`] parses, because the file's contents are
/// what feed every other flag's `env = ...` fallback; asking clap for this value
/// would mean parsing first, by which point those fallbacks have already been
/// resolved against an environment the file never reached. So the raw arguments
/// are scanned for `--env-file <path>` / `--env-file=<path>`, and only if that
/// finds nothing is `CHARTER_ENV_FILE` consulted. `global = true` means the flag
/// may appear before or after the subcommand, so the whole list is scanned.
pub fn peek_env_file() -> Option<PathBuf> {
    let args = std::env::args_os().skip(1);
    peek_env_file_in(args, std::env::var_os("CHARTER_ENV_FILE"))
}

/// `peek_env_file` with both of its inputs passed in, so tests can drive the
/// argv scan and the environment fallback without mutating process globals.
fn peek_env_file_in<I: Iterator<Item = OsString>>(
    mut args: I,
    from_env: Option<OsString>,
) -> Option<PathBuf> {
    while let Some(arg) = args.next() {
        if arg == "--env-file" {
            return args.next().map(PathBuf::from);
        }

        if let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--env-file=")) {
            return Some(PathBuf::from(value));
        }
    }

    from_env.map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;
    use clap::CommandFactory;

    /// Resolve against an explicit argument list, with `from_env` standing in
    /// for the process's `CHARTER_ENV_FILE`.
    fn peek(argv: &[&str], from_env: Option<&str>) -> Option<PathBuf> {
        let argv = argv.iter().copied().map(OsString::from);
        peek_env_file_in(argv, from_env.map(OsString::from))
    }

    #[test]
    fn the_space_form_of_the_flag_is_found() {
        let found = peek(&["--env-file", "custom.env"], None);

        assert_eq!(found, Some(PathBuf::from("custom.env")));
    }

    #[test]
    fn the_equals_form_of_the_flag_is_found() {
        let found = peek(&["--env-file=custom.env"], None);

        assert_eq!(found, Some(PathBuf::from("custom.env")));
    }

    #[test]
    fn the_flag_beats_the_environment() {
        let found = peek(&["--env-file", "argv.env"], Some("from-env.env"));

        assert_eq!(found, Some(PathBuf::from("argv.env")));
    }

    #[test]
    fn the_environment_is_used_when_the_flag_is_absent() {
        let found = peek(&["serve", "--port", "8080"], Some("from-env.env"));

        assert_eq!(found, Some(PathBuf::from("from-env.env")));
    }

    #[test]
    fn neither_source_yields_none() {
        assert_eq!(peek(&["serve"], None), None);
    }

    #[test]
    fn the_flag_is_found_after_a_subcommand() {
        let found = peek(&["mcp", "--env-file", "x.env"], None);

        assert_eq!(found, Some(PathBuf::from("x.env")));
    }

    /// Catches malformed `#[arg]` attributes — a `value_parser` whose output
    /// type contradicts the action, a duplicated long, and so on — at test time
    /// rather than on the first run of the binary.
    #[test]
    fn the_clap_definition_is_well_formed() {
        Cli::command().debug_assert();
    }
}
