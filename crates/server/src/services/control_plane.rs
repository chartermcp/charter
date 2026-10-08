//! The seam control-plane authentication plugs into.
//!
//! Core ships [`LocalAdminAuth`], which resolves the same session cookie or API
//! key the data plane uses and then requires `admin_since`. An add-on can swap
//! in its own [`ControlPlaneAuth`] via `AppState::with_control_plane_auth`.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use uuid::Uuid;

use crate::handlers::auth::principal::Principal;
use crate::state::AppState;

/// An authenticated control-plane operator.
#[derive(Debug, Clone)]
pub struct Operator {
    /// The `metadata_users` row the credential resolved to.
    pub user_id: Uuid,
    pub email: String,
    pub name: String,
    /// Recorded as `charter.auth.method` on the request span.
    pub auth_method: otel::AuthMethod,
    /// Extra identification for the audit label, e.g. `iss#sub`. `None` when
    /// the credential is a local one.
    pub detail: Option<String>,
}

/// Carries nothing on purpose: every failure renders the same `401`, so nobody
/// can work out which check they tripped.
#[derive(Debug)]
pub struct Unauthorized;

/// Decides who may reach `/registry`, `/mcp`, and `/api/admin`.
#[async_trait::async_trait]
pub trait ControlPlaneAuth: Send + Sync + 'static {
    /// Resolve the request's credential to an operator, or refuse it.
    ///
    /// Reads (and may consume) `parts`, so an implementation can extract
    /// headers or cookies the same way an axum extractor does.
    async fn resolve(&self, parts: &mut Parts, state: &AppState) -> Result<Operator, Unauthorized>;
}

/// Core's control-plane auth: an ordinary Charter credential whose user has
/// `admin_since` set.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalAdminAuth;

#[async_trait::async_trait]
impl ControlPlaneAuth for LocalAdminAuth {
    async fn resolve(&self, parts: &mut Parts, state: &AppState) -> Result<Operator, Unauthorized> {
        let principal = Principal::from_request_parts(parts, state)
            .await
            .map_err(|err| {
                tracing::warn!(auth.error = %err, "control-plane credential rejected");
                Unauthorized
            })?;

        let user = principal.user();
        if !user.is_admin() {
            tracing::warn!(user.id = %user.id, "control-plane request from a non-admin");
            return Err(Unauthorized);
        }

        let auth_method = match &principal {
            Principal::Session { .. } => otel::AuthMethod::Session,
            Principal::ApiKey { .. } => otel::AuthMethod::ApiKey,
            Principal::AccessToken { claims, .. } => {
                crate::handlers::auth::principal::access_token_auth_method(claims)
            }
        };

        Ok(Operator {
            user_id: user.id,
            email: user.email.clone(),
            name: user.name.clone(),
            auth_method,
            detail: None,
        })
    }
}
