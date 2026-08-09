//! The control-plane credential: a bearer JWT, and nothing else.
//!
//! Shares no code with the data plane's
//! [`Principal`](crate::handlers::auth::principal::Principal), so a session
//! cookie or API key can't reach these routes even by mistake. Being in the
//! `admins` table is itself the permission; there is no role to compare.

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use db::auth::AdminRow;
use oidc::Claims;
use validation::ErrorDocument;

use crate::services::admin::resolve_admin;
use crate::state::AppState;

/// An authenticated control-plane operator.
pub(crate) struct AdminPrincipal {
    pub(crate) admin: AdminRow,
    /// Kept so the audit trail records which external identity acted.
    pub(crate) claims: Claims,
}

/// Carries nothing on purpose: every failure renders the same `401`, so nobody
/// can work out which check they tripped.
#[derive(Debug)]
pub(crate) struct AdminRejection;

impl std::fmt::Display for AdminRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("control-plane authentication required")
    }
}

impl crate::telemetry::HandlerErrorCode for AdminRejection {
    /// Matches the `code` in the response body, so traces and clients agree.
    fn error_code(&self) -> &'static str {
        "unauthorized"
    }
}

impl IntoResponse for AdminRejection {
    fn into_response(self) -> Response {
        ErrorDocument::single(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Unauthorized",
            "control-plane authentication required",
        )
        .into_response_with(StatusCode::UNAUTHORIZED)
    }
}

impl FromRequestParts<AppState> for AdminPrincipal {
    type Rejection = AdminRejection;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, AdminRejection> {
        let admin_auth = state.admin_auth();

        let Some(validator) = admin_auth.validator() else {
            tracing::warn!(
                "control-plane request refused: no OIDC issuer is configured. \
                 Set OIDC_ISSUER_URL and OIDC_AUDIENCE, or run `charter dev`.",
            );
            return Err(AdminRejection);
        };

        let Some(token) = bearer_token(&parts.headers) else {
            return Err(AdminRejection);
        };

        let claims = match validator.verify(&token).await {
            Ok(claims) => claims,
            Err(err) => {
                // Logged in full here; the client only ever sees a 401.
                tracing::warn!(error = %err, "control-plane token rejected");
                return Err(AdminRejection);
            }
        };

        // Re-read every request, uncached: otherwise disabling an operator
        // wouldn't take effect until their token expired.
        match resolve_admin(admin_auth, &claims).await {
            Ok(admin) => Ok(Self { admin, claims }),
            Err(reason) => {
                tracing::warn!(
                    ?reason,
                    issuer = %claims.iss,
                    "control-plane token did not resolve to an admin",
                );
                Err(AdminRejection)
            }
        }
    }
}

/// Pull out the bearer token, accepting either capitalization.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
