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

// `#[component]`, `#[page]`, and `#[layout]` derive `Props` with a `builder`
// method that shares its name with a trait method. The generated item is not
// ours to rename.
#![allow(clippy::same_name_method)]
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
mod components;
mod error;
mod example;
mod form;
mod llms;
mod load;
mod loaded;
mod model;
mod pages;
mod prepare;
mod state;
mod try_it;

use std::sync::Arc;

use axum::Router;
use axum::extract::Path;
use axum::http::header;
use axum::response::{IntoResponse, Redirect};
use axum::routing::get;
use kernel::db::Database;
use topcoat::router::tower::TowerService;
use topcoat::runtime::RouterBuilderRuntimeExt;

use crate::pages::{auth_page, docs_layout, landing, mcp_page, registry_page, resource_page};
use crate::prepare::prepare_call;
use crate::state::DocsState;

pub use llms::{llms_disabled_from_env, llms_router};

/// Build the docs router. Owns its full `/docs/...` paths so the composition
/// root can `.merge` it alongside the API router.
///
/// `version` is shown in the header — pass the binary's `CARGO_PKG_VERSION`,
/// not the spec's `info.version` (the `openapi` crate's own version).
///
/// Styles and the Topcoat runtime are embedded in the binary and served from
/// `/docs/assets`. There is no asset directory beside the executable.
pub fn router(db: Arc<dyn Database>, display_name: String, version: &'static str) -> Router {
    let topcoat = topcoat::router::Router::builder()
        .app_context(DocsState {
            db,
            display_name,
            version,
        })
        .layout(docs_layout)
        .page(landing)
        .page(auth_page)
        .page(mcp_page)
        .page(registry_page)
        .page(resource_page)
        .route(prepare_call)
        .runtime()
        .build();
    let service = TowerService::new(topcoat);
    Router::new()
        .route("/docs/assets/style.css", get(style_css))
        .route("/docs/assets/runtime.js", get(runtime_js))
        .route("/docs/assets/try.js", get(try_js))
        .route("/docs/metadata/{group}", get(metadata_redirect))
        .route_service("/docs", service.clone())
        .route_service("/docs/{*path}", service)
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

/// `GET /docs/metadata/{group}` — permanent redirect to the renamed registry path.
async fn metadata_redirect(Path(group): Path<String>) -> Redirect {
    Redirect::permanent(&format!("/docs/registry/{group}"))
}

/// `GET /docs/assets/style.css` — the theme compiled into the binary.
async fn style_css() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/css; charset=utf-8"),
        )],
        include_str!(concat!(env!("OUT_DIR"), "/tailwind.css")),
    )
}

/// `GET /docs/assets/runtime.js` — the Topcoat browser runtime, embedded so the
/// release image stays a single binary.
#[allow(clippy::large_include_file)]
async fn runtime_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/javascript; charset=utf-8"),
        )],
        include_str!("../assets/runtime.js"),
    )
}

/// `GET /docs/assets/try.js` — sign-in, token storage, and the try-it `fetch`.
///
/// Kept beside the runtime script so the release image stays one binary. The
/// page calls into it from `data-docs-*` controls; the token never comes back
/// to a `/docs` route.
async fn try_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/javascript; charset=utf-8"),
        )],
        include_str!("../assets/try.js"),
    )
}
