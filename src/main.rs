mod cli;
mod commands;
mod env;

use crate::cli::Command;
use charter::Ctx;
use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Load `--env-file` before parsing so its values can feed clap's `env = ...`
    // fallbacks (endpoint, api_key, serve --addr, ...) as well as the command's
    // own runtime.
    if let Some(path) = cli::peek_env_file() {
        if let Err(e) = env::load(&path) {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    }

    let cli = cli::Cli::parse();
    let ctx = Ctx::new(cli.global.verbose);

    let result = match &cli.command {
        Command::Serve(args) => args.run(&ctx),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:?}");
            ExitCode::FAILURE
        }
    }
}
