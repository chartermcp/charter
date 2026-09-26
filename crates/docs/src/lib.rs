//! Server-rendered API documentation site.
//!
//! Serves a docs site under `/docs`, built from the same `OpenAPI` spec the
//! `openapi` crate generates from the live registry. See [`disabled_from_env`].
//! LLM-oriented Markdown lives at [`llms_router`] (`/llms.txt`,
//! `/llms-full.txt`).
//!
//! ```ignore
//! if !docs::disabled_from_env() {
//!     app = app.merge(docs::router(pool.clone()));
//! }
//! if !docs::llms_disabled_from_env() {
//!     app = app.merge(docs::llms_router(pool.clone(), name, version, base_url));
//! }
//! ```

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod build;
mod error;
mod example;
mod handlers;
mod llms;
mod load;
mod model;
mod state;
mod views;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use kernel::db::Database;

use crate::state::DocsState;

pub use llms::{llms_disabled_from_env, llms_router};

/// Build the docs router. Owns its full `/docs/...` paths so the composition
/// root can `.merge` it alongside the API router.
///
/// `version` is shown in the header — pass the binary's `CARGO_PKG_VERSION`,
/// not the spec's `info.version` (the `openapi` crate's own version).
pub fn router(db: Arc<dyn Database>, display_name: String, version: &'static str) -> Router {
    Router::new()
        .route("/docs", get(handlers::landing))
        .route("/docs/assets/style.css", get(handlers::style_css))
        .route("/docs/auth/{group}", get(handlers::auth_page))
        .route("/docs/registry/{group}", get(handlers::registry_page))
        .route("/docs/metadata/{group}", get(handlers::metadata_redirect))
        .route("/docs/{resource}", get(handlers::resource))
        .with_state(DocsState {
            db,
            display_name,
            version,
        })
}

/// Whether `CHARTER_DISABLE_DOCS` asks for the docs to be left unmounted.
/// Accepts `1`, `true`, `on`, or `yes`.
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_DOCS").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
