//! `charter setup` — scaffold a new project's local dev environment.

mod command;

mod clients;
mod templates;

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
