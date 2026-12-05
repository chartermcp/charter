//! `charter roles` — list the roles named on accounts and permission rows.
//!
//! A role is not its own table. Assigning one is `charter users update --role`
//! and `charter permissions create`. This command only reports what those two
//! have already written.

mod command;

#[cfg(test)]
mod parse;

#[cfg(test)]
use command::RolesCommand;
#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
