mod cli;
mod commands;

use crate::cli::Command;
use clap::Parser;
use snaapi::Ctx;

fn main() -> std::process::ExitCode {
    let cli = cli::Cli::parse();
    let ctx = Ctx::new(cli.global.verbose);

    let result = match &cli.command {
        Command::Serve(args) => args.run(&ctx),
    };

    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:?}");
            std::process::ExitCode::FAILURE
        }
    }
}
