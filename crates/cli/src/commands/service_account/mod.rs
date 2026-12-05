//! `charter service-account` — create machine identities and their keys.
//!
//! A service account is an ordinary user row with no credential row behind it,
//! so it can hold API keys but can never sign in. CLI-only: over the API, this
//! would let a privileged user issue themselves a credential that outlives
//! their own account.

mod command;

mod handlers;
mod json;
#[cfg(test)]
mod parse;

#[cfg(test)]
use command::ServiceAccountCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
use command::{KeyCommand, LS_COMMAND, Partial};
