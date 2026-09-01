//! The `charter` binary. Bootstrap only: resolve and load the env file, hand
//! off to `cli::run`, and turn the result into an exit code. The CLI itself
//! lives in the `cli` crate.

mod env;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Both resolved before the parse: the env file feeds clap's `env = ...`
    // fallbacks, and `--json` decides how a failure from either side of the
    // parse is rendered. `cli::run` owns the parsed `Cli` and has dropped it
    // by the time an error reaches here.
    let json = cli::wants_json();

    if let Err(e) = env::init(cli::peek_env_file().as_deref()) {
        cli::report_error(&e, json);
        return e.exit_code();
    }

    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            cli::report_error(&e, json);
            e.exit_code()
        }
    }
}
