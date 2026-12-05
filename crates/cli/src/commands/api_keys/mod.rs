//! `charter api-keys` — mint, list, and revoke API keys for any user.
//!
//! `charter admin key` and `charter service-account key` stay as the scoped
//! shortcuts. This command is the one that works for an ordinary user too.
//! The plaintext is printed once; only its hash is stored.

mod command;

#[cfg(test)]
mod parse;

#[cfg(test)]
use command::ApiKeysCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
