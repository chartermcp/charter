//! The gate on `/registry`, `/mcp`, `/api/admin` and the ledger. Delegates
//! the decision to the configured
//! [`ControlPlaneAuth`](crate::services::control_plane::ControlPlaneAuth).
//!
//! Being an operator is the entire decision, so there is no "allowed in but not
//! permitted" case and no `403` — every failure is the same `401`.
//!
//! On success the operator is stashed as a [`kernel::ledger::AuditSubject`], which is how
//! write handlers record who made a change without depending on this module.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use kernel::ledger::{AuditSubject, Entity};
use kernel::validation::{ErrorDocument, codes};

use crate::http::JsonApiRespond;
use crate::state::AppState;

/// Role recorded on traces. Fixed, because being an operator isn't a role — it
/// exists so control-plane traffic is separable on a dashboard.
const ADMIN_ROLE_ATTR: &str = "admin";

/// Reject anyone who isn't a control-plane operator.
pub(crate) async fn require_admin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let Ok(operator) = state.control_plane_auth().resolve(&mut parts, &state).await else {
        return unauthorized();
    };

    // Mirrors `resource_context`, so these requests still show up on the
    // auth dashboards.
    let scope = state.telemetry().current();
    scope.auth_method(operator.auth_method);
    scope.user_role(ADMIN_ROLE_ATTR);

    let label = operator.detail.as_ref().map_or_else(
        || operator.name.clone(),
        |detail| format!("{} ({detail})", operator.name),
    );
    let actor = AuditSubject(Entity {
        kind: "admin".to_owned(),
        id: operator.user_id.to_string(),
        label: Some(label),
    });
    let subject = actor.0.clone();
    parts.extensions.insert(actor);
    parts.extensions.insert(operator);

    kernel::ledger::scope_actor(subject, next.run(Request::from_parts(parts, body))).await
}

/// The one response for every rejection. Telling them apart would let a caller
/// work out which addresses are operators. Shared with the `?registry=true`
/// openapi variant, which gates on the same credential.
pub(crate) fn unauthorized() -> Response {
    ErrorDocument::single(
        StatusCode::UNAUTHORIZED.as_u16(),
        codes::UNAUTHENTICATED,
        "Unauthorized",
        "control-plane authentication required",
    )
    .into_response_with(StatusCode::UNAUTHORIZED)
}
