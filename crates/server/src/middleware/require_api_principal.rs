//! Gate on `/v1/mcp`: API key or Bearer access token → data-plane [`Actor`].
//!
//! Unlike [`super::require_admin`], this does not require an operator mark.
//! Session cookies are ignored — Resource MCP clients authenticate with
//! `Authorization: Bearer` (a `crt_…` key or a short-lived access token).

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kernel::v1::Actor;
use kernel::validation::{ErrorDocument, codes};

use crate::handlers::auth::actor::actor_from_principal;
use crate::handlers::auth::principal::{Principal, resolve_bearer_for_mcp};
use crate::http::JsonApiRespond;
use crate::http::bearer_token;
use crate::state::AppState;

/// Reject anyone without a valid Bearer API key or access token, then expose
/// their [`Actor`] for Resource MCP:
///
/// 1. [`kernel::v1::scope_actor`] on this request task — the session factory
///    snapshots it onto [`mcp_server::ApiService`] at initialize.
/// 2. Request extensions — rmcp forwards `Parts` into tool call extensions so
///    handlers can require the Bearer principal to match the session owner
///    (task-locals do not reach the session worker).
pub(crate) async fn require_api_principal(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let Some(token) = bearer_token::parse(&parts.headers) else {
        return unauthorized("Authorization Bearer token required");
    };

    let principal = match resolve_bearer_for_mcp(state.auth(), &token).await {
        Ok(principal) => principal,
        Err(err) => return IntoResponse::into_response(err),
    };

    let scope = state.telemetry().current();
    scope.auth_method(auth_method_of(&principal));
    if let Some(role) = principal.role() {
        scope.user_role(role);
    }

    let actor: Actor = actor_from_principal(&principal);
    parts.extensions.insert(actor.clone());
    let req = Request::from_parts(parts, body);
    kernel::v1::scope_actor(actor, next.run(req)).await
}

const fn auth_method_of(principal: &Principal) -> otel::AuthMethod {
    match principal {
        Principal::ApiKey { .. } => otel::AuthMethod::ApiKey,
        Principal::AccessToken { claims, .. } => {
            crate::handlers::auth::principal::access_token_auth_method(claims)
        }
        Principal::Session { .. } => otel::AuthMethod::Session,
    }
}

fn unauthorized(detail: impl Into<String>) -> Response {
    ErrorDocument::single(
        StatusCode::UNAUTHORIZED.as_u16(),
        codes::UNAUTHENTICATED,
        "Unauthorized",
        detail,
    )
    .into_response_with(StatusCode::UNAUTHORIZED)
}
