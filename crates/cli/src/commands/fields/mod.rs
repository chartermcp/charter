//! `charter fields` — manage reusable field definitions directly against
//! Postgres, without going through the HTTP API.
//!
//! A definition (`name`, `type`, `display_name`, `description`,
//! `content_type`, `enum_values`, `relations`) is resource-agnostic: the same
//! `title` field can be bound to many resources. Per-resource rules
//! (`required`, `sortable`, `searchable`, `unique`, `default_value`,
//! `validations`, `generated_from`) — and the physical data-key index some of
//! those provision — live on the binding, managed by `charter resources
//! attach`/`update-field`/`detach`.
//!
//! CLI-only, like `charter resources`: no HTTP route grants this. `--json`
//! is available on every subcommand so an AI agent driving this from a shell
//! gets structured output instead of columns.

mod command;

mod errors;
mod json;

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
