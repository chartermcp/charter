//! `charter webhooks` — manage outbound event hooks directly against the
//! database, without going through the HTTP API.
//!
//! CLI-only, like `charter resources`: no session is required. `--json` is
//! the global flag. The signing secret is never printed; nothing here writes
//! one, matching the HTTP API.

mod command;

mod errors;
mod handlers;
mod json;
#[cfg(test)]
mod parse;
mod validate;

use command::Draft;
#[cfg(test)]
use command::WebhooksCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
