use std::fmt;

/// Crate result type.
///
/// The defaulted `E` parameter means this also works as `Result<(), String>`
/// in validator closures, so importing it never collides with `std::result::Result`.
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug)]
pub(crate) enum Error {
    /// Reading or writing the terminal failed.
    Io(std::io::Error),

    /// Input ended (Ctrl-D, or a closed pipe) and there was no default to fall
    /// back on. Treat this as "the user gave up" and exit cleanly.
    Eof,

    /// The user was rejected `max_attempts` times. Carries the last complaint.
    Rejected(String),

    /// The user backed out of a picker with Esc or Ctrl-C. Only [`crate::prompt::Select`]
    /// produces this, and only in its arrow-key mode.
    Cancelled,

    /// The prompt itself was built wrong: an empty `Select` list, or a default
    /// index outside the list. This is a bug in the caller, not bad user input.
    Config(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "terminal i/o failed: {e}"),
            Self::Eof => write!(f, "no input provided"),
            Self::Rejected(msg) => write!(f, "invalid input: {msg}"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Config(msg) => write!(f, "misconfigured prompt: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Eof | Self::Rejected(_) | Self::Cancelled | Self::Config(_) => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
