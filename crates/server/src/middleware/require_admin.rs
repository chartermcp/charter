//! The gate on `/v1/metadata` and the ledger. Requires an [`AdminPrincipal`],
//! so a session cookie or API key can never get through.
//!
//! Being an admin is the entire decision, so there is no "allowed in but not
//! permitted" case and no `403` — every failure is the same `401`.
//!
//! On success the admin is stashed as a [`ledger::Actor`], which is how write
//! handlers record who made a change without depending on this module.

use axum::extract::{FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use ledger::{Actor, Entity};
use otel::AuthMethod;
use validation::ErrorDocument;

use crate::handlers::admin::principal::AdminPrincipal;
use crate::state::AppState;

/// Role recorded on traces. Fixed, because admins don't have roles — it exists
/// so control-plane traffic is separable on a dashboard.
const ADMIN_ROLE_ATTR: &str = "admin";

/// Reject anyone who isn't a control-plane operator.
pub(crate) async fn require_admin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let principal = match AdminPrincipal::from_request_parts(&mut parts, &state).await {
        Ok(principal) => principal,
        Err(err) => {
            tracing::warn!(auth.error = %err, "control-plane principal resolution failed");
            return unauthorized();
        }
    };

    // Mirrors `resource_context`, so these requests still show up on the
    // auth dashboards.
    let scope = state.telemetry().current();
    scope.auth_method(AuthMethod::Oidc);
    scope.user_role(ADMIN_ROLE_ATTR);

    // The label carries the external identity, so an audit record names more
    // than the local row.
    parts.extensions.insert(Actor(Entity {
        kind: "admin".to_owned(),
        id: principal.admin.id.to_string(),
        label: Some(format!(
            "{} ({}#{})",
            principal.admin.name, principal.claims.iss, principal.claims.sub
        )),
    }));

    next.run(Request::from_parts(parts, body)).await
}

/// The one response for every rejection. Telling them apart would let a caller
/// work out which addresses are operators.
fn unauthorized() -> Response {
    ErrorDocument::single(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Unauthorized",
        "control-plane authentication required",
    )
    .into_response_with(StatusCode::UNAUTHORIZED)
}
