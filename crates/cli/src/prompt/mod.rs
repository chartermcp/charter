//! Minimal line-based prompts for Charter's CLI.
//!
//! Every prompt is "write a line, read a line" by default, which means it keeps
//! working when stdin is a pipe, when there's no TTY, and under `cargo test`.
//! [`Select`] can also run as an arrow-key picker — see [`Select::keys`] — and
//! that is the only thing here that touches raw terminal mode.
//!
//! Three builders, each ending in `.interact()`.
//!
//! The sample is `ignore` because `prompt` is private. Merged doctests compile
//! outside this crate, so `crate::prompt` does not resolve.
//!
//! ```ignore
//! use crate::prompt::{Ask, Confirm, Select};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let name = Ask::text("Project name").default("charter").interact()?;
//! let port: u16 = Ask::new("Port").default(8080u16).interact()?;
//! let mode = Select::new("Mode", ["fast", "thorough"]).default(0).interact()?;
//! let ok = Confirm::new("Write config").default(true).interact()?;
//! # Ok(())
//! # }
//! ```
//!
//! # Behaviour worth knowing
//!
//! - Invalid input re-prompts up to `max_attempts` (3 by default) instead of
//!   returning an error on the first miss. `.max_attempts(1)` restores the
//!   fail-fast behaviour.
//! - Pressing enter takes the default. Defaults skip validation.
//! - Ctrl-D or a closed pipe takes the default if one exists, otherwise it
//!   returns [`Error::Eof`]. That makes `charter init < /dev/null` accept every
//!   default, which is usually what you want for scripted runs.
//! - Every builder has an `interact_on(&mut reader, &mut writer)` twin for tests.
//! - `Select::keys(true)` draws a highlighted list you move through with the
//!   arrow keys (or `k`/`j`); Enter picks, Esc or Ctrl-C gives [`Error::Cancelled`].
//!   The caller opts in, since only it knows whether stdin is a terminal it owns.
//!   `interact()` sets it from `stdin().is_terminal()`.

mod ask;
mod confirm;
mod error;
mod io;
mod picker;
mod select;

pub(crate) use ask::Ask;
pub(crate) use confirm::Confirm;
pub(crate) use error::Error;
pub(crate) use select::Select;

#[cfg(test)]
mod tests;
