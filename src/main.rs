//! The `charter` binary. Bootstrap only: resolve and load the env file, hand
//! off to `cli::run`, and turn the result into an exit code. The CLI itself
//! lives in the `cli` crate.

mod env;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Load the env file before parsing so its values feed clap's `env = ...`
    // fallbacks too. With no `--env-file`, this picks up `./.env` if present.
    if let Err(e) = env::init(cli::peek_env_file().as_deref()) {
        cli::report_error(e);
        return ExitCode::FAILURE;
    }

    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // `report_error` uses `Display`, not `Debug`: commands wrap
            // their real error in `io::Error::other`, whose `Debug` would
            // bury the message (e.g. config::Error::Validation) inside the
            // `Custom { .. }` wrapper.
            cli::report_error(e);
            ExitCode::FAILURE
        }
    }
}
