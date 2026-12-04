use std::fmt::Display;
use std::io::{self, BufRead, Write};
use std::str::FromStr;

use super::error::{Error, Result};
use super::io::{complain, read_line};

type Validator<T> = Box<dyn Fn(&T) -> Result<(), String>>;

/// Ask for a single line of input, parsed into `T`.
///
/// `T` only has to implement [`FromStr`], so `String`, `u16`, `PathBuf`,
/// `IpAddr` and your own types all work. Parsing happens inside the retry loop,
/// so a typo re-prompts instead of erroring out.
///
/// The sample is not compiled: `prompt` is private, and merged doctests cannot
/// import it.
///
/// ```ignore
/// # use crate::prompt::Ask;
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let name = Ask::text("Project name").default("charter").interact()?;
///
/// let port: u16 = Ask::new("Port")
///     .default(8080u16)
///     .validate(|p: &u16| {
///         if *p >= 1024 { Ok(()) } else { Err("must be 1024 or above".into()) }
///     })
///     .interact()?;
/// # Ok(())
/// # }
/// ```
pub(crate) struct Ask<T = String> {
    message: String,
    default: Option<T>,
    /// Rendered at build time, so `T` itself never needs to be `Display`.
    default_label: Option<String>,
    validators: Vec<Validator<T>>,
    max_attempts: usize,
}

impl Ask<String> {
    /// Convenience constructor for the common `String` case, so you don't have
    /// to annotate the type when inference can't see it.
    pub(crate) fn text(message: impl Into<String>) -> Self {
        Self::new(message)
    }
}

impl<T> Ask<T>
where
    T: FromStr + Display,
    T::Err: Display,
{
    /// Value returned when the user just presses enter. Shown in the prompt.
    ///
    /// Defaults are trusted: they bypass the validators, on the grounds that a
    /// default your own code supplied shouldn't be able to fail at runtime.
    ///
    /// For types that aren't [`Display`] (notably `PathBuf`), use
    /// [`Ask::default_labeled`].
    pub(crate) fn default(self, value: impl Into<T>) -> Self {
        let value = value.into();
        let label = value.to_string();
        self.default_labeled(value, label)
    }
}

impl<T> Ask<T>
where
    T: FromStr,
    T::Err: Display,
{
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            default: None,
            default_label: None,
            validators: Vec::new(),
            max_attempts: 3,
        }
    }

    /// Like [`Ask::default`], but you supply the text shown in the prompt.
    /// Use this for types without a [`Display`] impl.
    ///
    /// The sample is not compiled: `prompt` is private, and merged doctests cannot
    /// import it.
    ///
    /// ```ignore
    /// # use crate::prompt::Ask;
    /// # use std::path::PathBuf;
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let root: PathBuf = Ask::new("Project root")
    ///     .default_labeled(PathBuf::from("."), ".")
    ///     .interact()?;
    /// # Ok(())
    /// # }
    /// ```
    pub(crate) fn default_labeled(mut self, value: impl Into<T>, label: impl Into<String>) -> Self {
        self.default = Some(value.into());
        self.default_label = Some(label.into());
        self
    }

    /// Reject a parsed value with a message shown to the user. Chainable; all
    /// validators run in order and the first failure re-prompts.
    pub(crate) fn validate(mut self, f: impl Fn(&T) -> Result<(), String> + 'static) -> Self {
        self.validators.push(Box::new(f));
        self
    }

    /// How many times to re-prompt before giving up. Defaults to 3; set to 1
    /// for the "fail immediately" behaviour of the original Go package.
    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn max_attempts(mut self, n: usize) -> Self {
        self.max_attempts = n.max(1);
        self
    }

    /// Run against stdin/stdout.
    #[allow(dead_code)] // builder surface; commands call `interact_on`
    pub(crate) fn interact(self) -> Result<T> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        self.interact_on(&mut stdin.lock(), &mut stdout.lock())
    }

    /// Run against arbitrary streams. This is what the tests use.
    pub(crate) fn interact_on(mut self, reader: &mut dyn BufRead, writer: &mut dyn Write) -> Result<T> {
        let prompt = match &self.default_label {
            Some(label) => format!("{} [{}]: ", self.message, label),
            None => format!("{}: ", self.message),
        };

        let mut last = String::from("no input");

        for _ in 0..self.max_attempts {
            let raw = match read_line(reader, writer, &prompt) {
                Ok(line) => line,
                // Ctrl-D or closed pipe: fall back to the default if we have one.
                Err(Error::Eof) => return self.default.take().ok_or(Error::Eof),
                Err(e) => return Err(e),
            };

            if raw.is_empty() {
                if let Some(d) = self.default.take() {
                    return Ok(d);
                }
                "a value is required".clone_into(&mut last);
                complain(writer, &last)?;
                continue;
            }

            let value = match raw.parse::<T>() {
                Ok(v) => v,
                Err(e) => {
                    last = e.to_string();
                    complain(writer, &last)?;
                    continue;
                }
            };

            match self.validators.iter().try_for_each(|check| check(&value)) {
                Ok(()) => return Ok(value),
                Err(msg) => {
                    complain(writer, &msg)?;
                    last = msg;
                }
            }
        }

        Err(Error::Rejected(last))
    }
}
