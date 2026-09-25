//! Error type for the docs handlers.
//!
//! Render and database failures both surface as a plain-text 500, mirroring
//! `internal_error` in `crates/server/src/handlers/openapi.rs`. A missing
//! resource is *not* an error — handlers render the HTML 404 page directly.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

#[derive(Debug)]
pub(crate) enum DocsError {
    /// Failed to load registry rows.
    Database(kernel::db::Error),
    /// An askama template failed to render (effectively impossible at runtime
    /// since templates are compile-checked, but the API is fallible).
    Render(askama::Error),
}

impl From<kernel::db::Error> for DocsError {
    fn from(err: kernel::db::Error) -> Self {
        Self::Database(err)
    }
}

impl From<askama::Error> for DocsError {
    fn from(err: askama::Error) -> Self {
        Self::Render(err)
    }
}

impl IntoResponse for DocsError {
    fn into_response(self) -> Response {
        match &self {
            Self::Database(err) => tracing::error!(error = %err, "docs: failed to load registry"),
            Self::Render(err) => tracing::error!(error = %err, "docs: template render failed"),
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
