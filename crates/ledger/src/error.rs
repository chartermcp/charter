//! Errors surfaced by the [`Ledger`](crate::Ledger) backends and the read
//! handlers.
//!
//! The enum is wasm-safe (no sqlx): the raw-driver case becomes
//! [`Error::Backend`], so the type compiles for `wasm32`. Each backend adds its
//! own driver conversion under its feature, and the axum/JSON:API response
//! mapping rides the native `sqlx` feature alongside the read handlers.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ledger record not found")]
    NotFound,

    #[error("serialize ledger record: {0}")]
    Serialize(#[source] serde_json::Error),

    /// Any backend failure with no structured classification (the wasm-safe
    /// replacement for wrapping a raw driver error). The native build routes
    /// sqlx errors through [`kernel`]'s constraint classification for the
    /// message; the cloudflare build carries the tokio-postgres message.
    #[error("{0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Route raw `sqlx` errors through [`kernel`]'s constraint classification so a
/// unique-key collision, etc. surfaces with a structured message.
#[cfg(feature = "sqlx")]
impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        Self::Backend(kernel::Error::from(err).to_string())
    }
}

/// The Cloudflare backend's analogue: carry the tokio-postgres message.
#[cfg(feature = "cloudflare")]
impl From<tokio_postgres::Error> for Error {
    fn from(err: tokio_postgres::Error) -> Self {
        Self::Backend(err.to_string())
    }
}

/// Native-only JSON:API response mapping for the read handlers. Gated with the
/// `sqlx` feature so the wasm build pulls in neither `axum` nor `validation`.
#[cfg(feature = "sqlx")]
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
