//! Request gating for the metadata router.
//!
//! - `require_setup`: short-circuits with a clear 503 when the registry
//!   schema isn't initialized, instead of letting handlers issue queries
//!   that produce generic 500s. Path: if the cached `SetupState` says
//!   ready, pass through. Otherwise re-probe with
//!   `db::Manager::table_exists("resources")` — `snaapi import` may have
//!   run while the server was up, in which case we flip the flag and pass
//!   through. If the probe still says no, return `ApiError::SetupRequired`.
//!
//! - `require_admin`: resolves the request's `auth::Principal` (cookie OR
//!   bearer) and rejects anyone whose `role` doesn't match the configured
//!   admin role. All auth-resolution failures collapse to a single 401
//!   `unauthorized` envelope — the metadata caller doesn't need to
//!   distinguish missing vs invalid vs expired credentials, and the auth
//!   crate already logs the specifics via tracing.

use auth::Principal;
use axum::extract::{FromRequestParts, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use db::Manager;

use crate::AppState;
use crate::error::ApiError;

const CANARY_TABLE: &str = "resources";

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

pub(crate) async fn require_admin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let Ok(principal) = Principal::from_request_parts(&mut parts, &state.auth).await else {
        return ApiError::Unauthorized.into_response();
    };

    if principal.user().role.as_deref() != Some(state.auth.config.admin_role.as_str()) {
        return ApiError::Forbidden.into_response();
    }

    next.run(Request::from_parts(parts, body)).await
}
