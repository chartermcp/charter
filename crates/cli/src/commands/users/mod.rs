//! `charter users` — manage accounts directly against the database.
//!
//! An ordinary user is not an operator and is not a service account. Grant
//! control-plane access with `charter admin`, and create a passwordless
//! machine identity with `charter service-account`. This command does neither,
//! and it does not mint an API key.

mod command;

mod errors;
mod handlers;
mod json;
#[cfg(test)]
mod parse;
pub(crate) use handlers::list_every;

#[cfg(test)]
use command::UsersCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
