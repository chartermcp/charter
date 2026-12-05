//! Error type for the docs handlers.
//!
//! Database failures surface as a plain-text 500, mirroring `internal_error`
//! in `crates/http/src/handlers/openapi.rs`. A missing resource is not an
//! error — pages render the HTML 404 directly.

use std::fmt;

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

#[derive(Debug)]
pub(crate) enum DocsError {
    /// Failed to load registry rows.
    Database(database::db::Error),
}

impl From<database::db::Error> for DocsError {
    fn from(err: database::db::Error) -> Self {
        Self::Database(err)
    }
}

impl fmt::Display for DocsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(err) => write!(formatter, "registry lookup failed: {err}"),
        }
    }
}

impl IntoResponse for DocsError {
    fn into_response(self) -> Response {
        match &self {
            Self::Database(err) => tracing::error!(error = %err, "docs: failed to load registry"),
        }
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            [(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("text/plain; charset=utf-8"),
            )],
            "internal error",
        )
            .into_response()
    }
}
