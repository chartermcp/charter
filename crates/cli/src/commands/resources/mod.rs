//! `charter resources` — manage registry resources, their backing data
//! tables, and their bound fields directly against Postgres, without going
//! through the HTTP API.
//!
//! CLI-only, like `charter admin` and `charter service-account`: no HTTP
//! route grants this. `--json` is available on every subcommand so an AI
//! agent driving this from a shell gets structured output instead of columns.

mod command;

mod errors;
mod json;

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
