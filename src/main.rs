mod cli;
mod commands;

use crate::cli::Command;
use charter::Ctx;
use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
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
