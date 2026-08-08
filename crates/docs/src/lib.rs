//! Server-rendered API documentation site.
//!
//! Serves a three-column docs site under `/docs`, driven by the same `OpenAPI`
//! spec the `openapi` crate generates from the live registry. Mounted at the
//! root by the composition root and gated by [`disabled_from_env`].
//!
//! ```ignore
//! if !docs::disabled_from_env() {
//!     app = app.merge(docs::router(pool.clone()));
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
mod load;
mod model;
mod state;
mod views;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use db::Database;

use crate::state::DocsState;

/// Build the docs router. Owns its full `/docs/...` paths so the composition
/// root can `.merge` it alongside the API router.
///
/// `version` is shown in the header — pass the binary's `CARGO_PKG_VERSION`,
/// not the spec's `info.version` (the `openapi` crate's own version).
///
/// Routes:
///   - `/docs`                    — introduction + resource index
///   - `/docs/auth/{group}`       — authentication reference page
///   - `/docs/metadata/{group}`   — admin (registry) reference page
///   - `/docs/{resource}`         — per-resource reference page
///   - `/docs/assets/style.css`   — embedded stylesheet
pub fn router(db: Arc<dyn Database>, display_name: String, version: &'static str) -> Router {
    Router::new()
        .route("/docs", get(handlers::landing))
        .route("/docs/assets/style.css", get(handlers::style_css))
        .route("/docs/auth/{group}", get(handlers::auth_page))
        .route("/docs/metadata/{group}", get(handlers::metadata_page))
        .route("/docs/{resource}", get(handlers::resource))
        .with_state(DocsState {
            db,
            display_name,
            version,
        })
}

/// Honor `CHARTER_DISABLE_DOCS` (opt-out); truthy values (`1`/`true`/`on`/`yes`)
/// tell the composition root to skip mounting the docs router.
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_DOCS").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
