//! Errors surfaced by the [`Ledger`](crate::ledger::Ledger) backend and the read
//! handlers. Raw-driver failures collapse into [`Error::Backend`], routed
//! through [`kernel`]'s constraint classification for the message.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ledger record not found")]
    NotFound,

    #[error("serialize ledger record: {0}")]
    Serialize(#[source] serde_json::Error),

    /// Any backend failure with no structured classification.
    #[error("{0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        Self::Backend(crate::Error::from(err).to_string())
    }
}

impl Error {
    /// HTTP status and JSON:API error parts for delivery adapters.
    #[must_use]
    pub fn http_parts(self) -> (u16, &'static str, &'static str, String) {
        match self {
            Self::NotFound => (
                404,
                kernel::validation::codes::NOT_FOUND,
                "Not Found",
                "ledger record not found".to_owned(),
            ),
            Self::Backend(msg) => {
                tracing::error!(error = %msg, "ledger database error");
                (
                    500,
                    kernel::validation::codes::INTERNAL_ERROR,
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            Self::Serialize(err) => {
                tracing::error!(error = %err, "ledger serialization error");
                (
                    500,
                    kernel::validation::codes::INTERNAL_ERROR,
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
        }
    }
}
