//! Errors surfaced by the [`Ledger`](crate::Ledger) backend and the read
//! handlers.
//!
//! Raw-driver failures collapse into [`Error::Backend`]; sqlx errors route
//! through [`kernel`]'s constraint classification for the message, and the
//! axum/JSON:API response mapping lives alongside the read handlers.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ledger record not found")]
    NotFound,

    #[error("serialize ledger record: {0}")]
    Serialize(#[source] serde_json::Error),

    /// Any backend failure with no structured classification. sqlx errors are
    /// routed through [`kernel`]'s constraint classification for the message.
    #[error("{0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Route raw `sqlx` errors through [`kernel`]'s constraint classification so a
/// unique-key collision, etc. surfaces with a structured message.
impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        Self::Backend(kernel::Error::from(err).to_string())
    }
}

/// JSON:API response mapping for the read handlers.
mod response {
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use validation::ErrorDocument;

    use super::Error;

    impl IntoResponse for Error {
        fn into_response(self) -> Response {
            let (status, code, title, detail) = self.parts();
            ErrorDocument::single(status, code, title, detail).into_response_with(status)
        }
    }

    impl Error {
        fn parts(self) -> (StatusCode, &'static str, &'static str, String) {
            match self {
                Self::NotFound => (
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Not Found",
                    "ledger record not found".to_owned(),
                ),
                Self::Backend(msg) => {
                    tracing::error!(error = %msg, "ledger database error");
                    internal()
                }
                Self::Serialize(err) => {
                    tracing::error!(error = %err, "ledger serialization error");
                    internal()
                }
            }
        }
    }

    fn internal() -> (StatusCode, &'static str, &'static str, String) {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal Server Error",
            "an internal error occurred".to_owned(),
        )
    }
}
