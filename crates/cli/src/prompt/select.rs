use std::fmt::Display;
use std::io::{self, BufRead, IsTerminal, Write};

use super::error::{Error, Result};
use super::io::{complain, read_line};
use super::picker;

/// Pick one item from a list.
///
/// Returns the item itself rather than a `(String, usize)` pair, so an enum in
/// gives an enum out and there's no index bookkeeping at the call site. Use
/// [`Select::interact_indexed`] if you do need the position.
///
/// Two modes. By default the list is numbered and you type a number, which
/// works over a pipe and under `cargo test`. [`Select::keys`] switches to an
/// arrow-key picker with a highlighted row; the caller opts in, because only it
/// knows whether stdin is a terminal it owns.
///
/// The sample is not compiled: `prompt` is private, and merged doctests cannot
/// import it.
///
/// ```ignore
/// # use crate::prompt::Select;
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mode = Select::new("Select a mode", ["fast", "thorough"])
///     .default(0)
///     .interact()?;
/// # Ok(())
/// # }
/// ```
pub(crate) struct Select<T> {
    message: String,
    items: Vec<T>,
    default: Option<usize>,
    max_attempts: usize,
    keys: bool,
}

impl<T: Display> Select<T> {
    pub(crate) fn new(message: impl Into<String>, items: impl IntoIterator<Item = T>) -> Self {
        Self {
            message: message.into(),
            items: items.into_iter().collect(),
            default: None,
            max_attempts: 3,
            keys: false,
        }
    }

    /// Use the arrow-key picker instead of the numbered list.
    ///
    /// Only pass `true` when stdin is a terminal: the picker puts it in raw
    /// mode and reads key events, which would hang against a pipe. Ignored by
    /// [`Select::interact_indexed_on`]'s numbered path when `false`.
    #[must_use]
    pub(crate) const fn keys(mut self, yes: bool) -> Self {
        self.keys = yes;
        self
    }

    /// Zero-based index of the item used when the user presses enter. The
    /// prompt displays it one-based, matching the list.
    pub(crate) const fn default(mut self, index: usize) -> Self {
        self.default = Some(index);
        self
    }

    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn max_attempts(mut self, n: usize) -> Self {
        self.max_attempts = n.max(1);
        self
    }

    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn interact(self) -> Result<T> {
        Ok(self.interact_indexed()?.1)
    }

    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn interact_indexed(self) -> Result<(usize, T)> {
        let keys = io::stdin().is_terminal();
        let stdin = io::stdin();
        let stdout = io::stdout();
        self.keys(keys)
            .interact_indexed_on(&mut stdin.lock(), &mut stdout.lock())
    }

    pub(crate) fn interact_on(self, reader: &mut dyn BufRead, writer: &mut dyn Write) -> Result<T> {
        Ok(self.interact_indexed_on(reader, writer)?.1)
    }

    pub(crate) fn interact_indexed_on(
        mut self,
        reader: &mut dyn BufRead,
        writer: &mut dyn Write,
    ) -> Result<(usize, T)> {
        if self.items.is_empty() {
            return Err(Error::Config("select needs at least one item"));
        }
        if let Some(d) = self.default {
            if d >= self.items.len() {
                return Err(Error::Config("default index is outside the item list"));
            }
        }

        if self.keys {
            let labels: Vec<String> = self.items.iter().map(ToString::to_string).collect();
            // Re-borrowed so the crossterm macros see a sized writer.
            let mut sized = writer;
            let index = picker::pick(&self.message, &labels, self.default.unwrap_or(0), &mut sized)?;
            return Ok((index, self.items.swap_remove(index)));
        }

        for (i, item) in self.items.iter().enumerate() {
            writeln!(writer, "  {} - {}", i + 1, item)?;
        }

        let prompt = match self.default {
            Some(d) => format!("{} [{}]: ", self.message, d + 1),
            None => format!("{}: ", self.message),
        };

        let mut last = String::from("no input");

        for _ in 0..self.max_attempts {
            let raw = match read_line(reader, writer, &prompt) {
                Ok(line) => line,
                Err(Error::Eof) => {
                    return match self.default {
                        Some(d) => Ok((d, self.items.swap_remove(d))),
                        None => Err(Error::Eof),
                    };
                }
                Err(e) => return Err(e),
            };

            if raw.is_empty() {
                if let Some(d) = self.default {
                    return Ok((d, self.items.swap_remove(d)));
                }
                last = format!("enter a number from 1 to {}", self.items.len());
                complain(writer, &last)?;
                continue;
            }

            // Parse as usize so "0" and "-1" are rejected by the range check
            // rather than wrapping into a panic, which is the bug in the Go version.
            match raw.parse::<usize>() {
                Ok(n) if (1..=self.items.len()).contains(&n) => {
                    let index = n - 1;
                    return Ok((index, self.items.swap_remove(index)));
                }
                _ => {
                    last = format!("enter a number from 1 to {}", self.items.len());
                    complain(writer, &last)?;
                }
            }
        }

        Err(Error::Rejected(last))
    }
}
