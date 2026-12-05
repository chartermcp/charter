//! The `charter` command-line interface: argument definitions, and dispatch
//! from a parsed subcommand to the crate that implements it.
//!
//! The binary itself is deliberately thin — it loads the env file, calls
//! [`run`], and turns the result into an exit code — so this crate's wiring
//! is testable without going through a process.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod args;
mod audit;
mod commands;
mod ctx;
mod error;
mod excel;
mod flags;
mod http_client;
mod interactive;
mod json;
mod logging;
mod output;
mod prompt;
mod registry_errors;
mod schema;
mod settings;
mod table;
mod telemetry;

pub use args::{peek_env_file, wants_json};
pub use error::{CliError, Code};
pub use output::report_error;

/// Every command's result. The error carries a code, a cause, and next steps.
pub type Result<T> = std::result::Result<T, CliError>;

use args::{Cli, Command};
use clap::{CommandFactory, Parser};
use ctx::Ctx;

/// Parse the command line and dispatch to the chosen subcommand.
///
/// The caller must have loaded the env file already — see [`peek_env_file`].
/// A parse failure never returns: clap prints its own diagnostic and exits.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let verbosity = cli.global.verbose;
    // Must happen before `Ctx` exists (its handle is one of `Ctx`'s fields)
    // and before the dispatch below: any subcommand may log or emit a span
    // before a sink exists otherwise.
    let telemetry = telemetry::install(verbosity);
    let ctx = Ctx::new(verbosity, cli.global.json, telemetry);

    let result = match &cli.command {
        Command::Serve(args) => args.run(&ctx),
        Command::Dev(args) => args.run(&ctx),
        Command::Work(args) => args.run(&ctx),
        Command::Migrate(args) => args.run(&ctx),
        Command::Health(args) => args.run(&ctx),
        Command::Upgrade(args) => args.run(&ctx),
        Command::Import(args) => args.run(&ctx),
        Command::Setup(args) => args.run(&ctx),
        Command::Export(args) => args.run(&ctx),
        Command::Mcp(args) => args.run(&ctx),
        Command::ServiceAccount(args) => args.run(&ctx),
        Command::Admin(args) => args.run(&ctx),
        Command::Resources(args) => args.run(&ctx),
        Command::Fields(args) => args.run(&ctx),
        Command::Permissions(args) => args.run(&ctx),
        Command::Webhooks(args) => args.run(&ctx),
        Command::Users(args) => args.run(&ctx),
        Command::ApiKeys(args) => args.run(&ctx),
        Command::Roles(args) => args.run(&ctx),
        Command::Org(args) => args.run(&ctx),
        Command::License(args) => args.run(),
        Command::DumpCli(args) => args.run(&Cli::command()),
    };

    // Flush batched spans/metrics before exit, on both the success and
    // error path — a failing subcommand still ran queries or jobs worth
    // exporting, and returning early would otherwise skip this.
    telemetry::shutdown(&ctx.telemetry());

    result
}
