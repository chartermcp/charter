//! `require_setup`: the gate that keeps a router closed (503 `setup_required`)
//! until the instance is installed.
//!
//! Probes the `setup` table on every request to a gated route — the data plane,
//! auth surface, and the registry. A row with `installed_at` set means setup is
//! complete; anything else (no row, or a probe error) yields a 503 pointing the
//! caller at `POST /v1/metadata/setup`.
//!
//! Ported from `crates/api/src/middleware/require_setup.rs`.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use validation::ErrorDocument;

use crate::services::install::is_installed;
use crate::state::AppState;

pub(crate) async fn require_setup(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    match is_installed(&state.pool()).await {
        Ok(true) => next.run(req).await,
        Ok(false) => setup_required(),
        Err(err) => {
            tracing::error!(error = %err, "setup probe failed");
            setup_required()
        }
    }
}

fn setup_required() -> Response {
    ErrorDocument::single(
        StatusCode::SERVICE_UNAVAILABLE,
        "setup_required",
        "Service Unavailable",
        "the instance has not completed setup; POST /v1/metadata/setup to install",
    )
    .into_response_with(StatusCode::SERVICE_UNAVAILABLE)
}
