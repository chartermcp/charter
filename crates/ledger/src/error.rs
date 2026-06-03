//! Errors surfaced by the [`Ledger`](crate::Ledger) repository and the read
//! handlers, mapped to JSON:API error documents via the shared [`validation`]
//! envelope.
//!
//! A thin wrapper over [`kernel`]'s structured database errors plus the
//! serialization step that turns a typed [`Entity`](crate::Entity) into jsonb.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use thiserror::Error;
use validation::ErrorDocument;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ledger record not found")]
    NotFound,

    #[error("database error: {0}")]
    Database(#[from] kernel::Error),

    #[error("serialize ledger record: {0}")]
    Serialize(#[source] serde_json::Error),
}

/// Route raw `sqlx` errors through [`kernel`]'s constraint classification so a
/// unique-key collision, etc. surfaces as a structured [`kernel::Error`].
impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(kernel::Error::from(err))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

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
            Self::Database(err) => {
                tracing::error!(error = %err, "ledger database error");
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
