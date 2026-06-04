//! Admin gating for the metadata router.
//!
//! The setup gate is the shared [`setup::require_setup`] middleware (mounted in
//! [`crate::router`]); this module owns only the admin check.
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
use ledger::{Actor, Entity};

use crate::AppState;
use crate::error::ApiError;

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

    // Stash the resolved admin as a ledger `Actor` so the registry write
    // handlers — including those in the `fields`/`webhooks` crates, which must
    // not depend on `auth` — can record who made the change without re-running
    // auth resolution.
    let user = principal.user();
    parts.extensions.insert(Actor(Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.name.clone()),
    }));

    next.run(Request::from_parts(parts, body)).await
}
