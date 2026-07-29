//! The `charter` binary.
//!
//! Bootstrap only: resolve and load the env file, hand off to `cli::run`, and
//! turn the result into an exit code. The CLI itself — arguments, subcommands,
//! dispatch — lives in the `cli` crate.

mod env;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Load the env file before parsing so its values can feed clap's `env = ...`
    // fallbacks as well as the command's own runtime. With no `--env-file`, this
    // picks up `./.env` when there is one. This ordering is the reason the
    // binary still exists as more than a one-liner.
    if let Err(e) = env::init(cli::peek_env_file().as_deref()) {
        cli::report_error(e);
        return ExitCode::FAILURE;
    }

    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // `report_error` formats `e` with `Display`, not `Debug`: commands
            // wrap their real error in `io::Error::other`, whose `Display`
            // forwards to the inner error while `Debug` prints the
            // `Custom { kind, error: .. }` wrapper and every nested struct
            // field. That difference is load-bearing for config import,
            // which builds a message naming the offending entity and rule
            // (see `config::Error::Validation`) — `Debug` buried it in the
            // error's internals.
            cli::report_error(e);
            ExitCode::FAILURE
        }
    }
}
