use std::fmt;

/// Crate result type.
///
/// The defaulted `E` parameter means this also works as `Result<(), String>`
/// in validator closures, so importing it never collides with `std::result::Result`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug)]
pub enum Error {
    /// Reading or writing the terminal failed.
    Io(std::io::Error),

    /// Input ended (Ctrl-D, or a closed pipe) and there was no default to fall
    /// back on. Treat this as "the user gave up" and exit cleanly.
    Eof,

    /// The user was rejected `max_attempts` times. Carries the last complaint.
    Rejected(String),

    /// The user backed out of a picker with Esc or Ctrl-C. Only [`crate::Select`]
    /// produces this, and only in its arrow-key mode.
    Cancelled,

    /// The prompt itself was built wrong: an empty `Select` list, or a default
    /// index outside the list. This is a bug in the caller, not bad user input.
    Config(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "terminal i/o failed: {e}"),
            Error::Eof => write!(f, "no input provided"),
            Error::Rejected(msg) => write!(f, "invalid input: {msg}"),
            Error::Cancelled => write!(f, "cancelled"),
            Error::Config(msg) => write!(f, "misconfigured prompt: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
