//! The `charter` command-line interface: argument definitions, and the
//! dispatch from a parsed subcommand to the crate that implements it.
//!
//! The binary is deliberately thin — it loads the env file, calls [`run`], and
//! turns the result into an exit code. Everything else lives here, so the
//! composition root's wiring is testable without going through a process.
//!
//! Loading the env file has to happen *before* [`run`], because the file's
//! contents are what feed every flag's `env = ...` fallback. [`peek_env_file`]
//! exists for that: it resolves which file to load without a full parse.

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
mod commands;
mod ctx;
mod flags;
mod logging;
mod output;
mod settings;
mod telemetry;

pub use args::peek_env_file;
pub use output::report_error;

use args::{Cli, Command};
use clap::Parser;
use ctx::Ctx;

/// Parse the command line and dispatch to the chosen subcommand.
///
/// The caller must have loaded the env file already — see [`peek_env_file`].
///
/// A parse failure never returns: clap prints its own diagnostic and exits, the
/// same as it did when this lived in `main`.
pub fn run() -> std::io::Result<()> {
    let cli = Cli::parse();
    let verbosity = cli.global.verbose;
    // Installs exactly one `tracing` subscriber — see `crate::telemetry` for
    // which one, and why it has to happen before `Ctx` exists: the handle it
    // returns is one of `Ctx`'s fields. Still runs before the dispatch
    // `match` below, same as `logging::install` used to: no subcommand,
    // `mcp` included, can log or emit a span before a sink exists.
    let telemetry = telemetry::install(verbosity);
    let ctx = Ctx::new(verbosity, telemetry);

    let result = match &cli.command {
        Command::Serve(args) => args.run(&ctx),
        Command::Dev(args) => args.run(&ctx),
        Command::Work(args) => args.run(&ctx),
        Command::Migrate(args) => args.run(&ctx),
        Command::Init(args) => args.run(&ctx),
        Command::Import(args) => args.run(&ctx),
        Command::Export(args) => args.run(&ctx),
        Command::Mcp(args) => args.run(&ctx),
    };

    // Flush batched spans/metrics before the process exits. Runs on both the
    // success and error path — a failing subcommand still ran queries, jobs,
    // or requests worth exporting, and `?`-style early return from this
    // function would otherwise skip it entirely.
    telemetry::shutdown(&ctx.telemetry());

    result
}
