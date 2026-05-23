//! Short-circuits requests with a clear 503 when the registry schema isn't
//! initialized, instead of letting handlers issue queries that produce
//! generic 500s.
//!
//! Path: if the cached `SetupState` says ready, pass through. Otherwise
//! re-probe with `db::Manager::table_exists("sn_resources")` — `snaapi import`
//! may have run while the server was up, in which case we flip the flag and
//! pass through. If the probe still says no, return `ApiError::SetupRequired`.

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use db::Manager;

use crate::AppState;
use crate::error::ApiError;

const CANARY_TABLE: &str = "sn_resources";

pub(crate) async fn require_setup(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if state.setup.is_ready() {
        return next.run(req).await;
    }

    match Manager::new(state.pool.clone())
        .table_exists(CANARY_TABLE)
        .await
    {
        Ok(true) => {
            state.setup.mark_ready();
            next.run(req).await
        }
        Ok(false) => ApiError::SetupRequired.into_response(),
        Err(err) => {
            tracing::error!(error = %err, "setup probe failed");
            ApiError::SetupRequired.into_response()
        }
    }
}
