use std::io::{self, BufRead, Write};

use super::error::{Error, Result};
use super::io::{complain, read_line};

/// Ask a yes/no question.
///
/// Unlike the Go original, which treated any input without a `y` as "no", this
/// only accepts `y`/`yes`/`n`/`no` (case-insensitive) and re-prompts on
/// anything else. Silently reading a typo as "no" is how you end up skipping a
/// step the user meant to take.
///
/// The sample is not compiled: `prompt` is private, and merged doctests cannot
/// import it.
///
/// ```ignore
/// # use crate::prompt::Confirm;
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// if Confirm::new("Overwrite charter.toml").default(false).interact()? {
///     // ...
/// }
/// # Ok(())
/// # }
/// ```
pub(crate) struct Confirm {
    message: String,
    default: Option<bool>,
    max_attempts: usize,
}

impl Confirm {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            default: None,
            max_attempts: 3,
        }
    }

    /// Answer used when the user presses enter. Shown as the capitalised
    /// option in the `[y/N]` hint.
    pub(crate) const fn default(mut self, value: bool) -> Self {
        self.default = Some(value);
        self
    }

    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn max_attempts(mut self, n: usize) -> Self {
        self.max_attempts = n.max(1);
        self
    }

    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn interact(self) -> Result<bool> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        self.interact_on(&mut stdin.lock(), &mut stdout.lock())
    }

    pub(crate) fn interact_on(self, reader: &mut dyn BufRead, writer: &mut dyn Write) -> Result<bool> {
        let hint = match self.default {
            Some(true) => "[Y/n]",
            Some(false) => "[y/N]",
            None => "[y/n]",
        };
        let prompt = format!("{} {}: ", self.message, hint);

        for _ in 0..self.max_attempts {
            let raw = match read_line(reader, writer, &prompt) {
                Ok(line) => line,
                Err(Error::Eof) => return self.default.ok_or(Error::Eof),
                Err(e) => return Err(e),
            };

            if raw.is_empty() {
                if let Some(d) = self.default {
                    return Ok(d);
                }
                complain(writer, "please answer y or n")?;
                continue;
            }

            match raw.to_ascii_lowercase().as_str() {
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => complain(writer, "please answer y or n")?,
            }
        }

        Err(Error::Rejected("expected y or n".to_owned()))
    }
}
