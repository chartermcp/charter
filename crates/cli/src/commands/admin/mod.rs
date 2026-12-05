//! `charter admin` — grant and revoke control-plane access.
//!
//! An admin is an ordinary user row carrying an `admin_since` mark. This
//! command writes it. `POST /setup` also writes it, once, when
//! `CHARTER_SETUP_TOKEN` is set and no operator exists yet.

mod command;

mod handlers;
mod json;
#[cfg(test)]
mod parse;

#[cfg(test)]
use command::AdminCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
use command::{KeyCommand, LS_COMMAND, Partial};
