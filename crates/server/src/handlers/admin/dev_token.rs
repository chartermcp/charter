//! `POST /api/admin/dev-token` — trade an admin's email and password for a
//! short-lived token.
//!
//! Only registered when a dev issuer exists, which only `charter dev` can
//! produce. It isn't disabled in production; it simply isn't there.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use validation::{Document, Valid, Validate, ValidationErrors, resource};

use crate::handlers::auth::client_ip;
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, throttle};
use crate::state::AppState;

/// How long a dev token lasts: about one working session.
const TOKEN_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Deserialize)]
pub(crate) struct DevTokenRequest {
    pub(crate) email: String,
    pub(crate) password: String,
}

impl Validate for DevTokenRequest {
    /// Empty fields are left to the handler, so they fail the same way a wrong
    /// password does.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Valid(body): Valid<DevTokenRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "dev_token", "admin", async {
        let admin_auth = state.admin_auth();

        // Unreachable while the route is only mounted alongside an issuer, but
        // refusing beats panicking if that ever changes.
        let Some(issuer) = admin_auth.dev_issuer() else {
            return Err(AuthError::Forbidden);
        };

        let ip = client_ip(&headers);
        let email = body.email.trim().to_lowercase();
        let scope = format!("admin-dev-token:{email}");
        let throttles = state.auth().token_throttles();
        let window_cutoff = throttle::window_cutoff(Utc::now());

        // Before hashing, so a locked-out attacker can't keep us busy.
        throttle::check_and_throttle(&throttles, &scope, &ip, window_cutoff).await?;

        let admin = admin_auth.admins().find_by_email(&email).await?;

        // No such admin, no password set, wrong password, and disabled all
        // fail identically.
        let Some(admin) = admin.filter(|a| !a.disabled) else {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        };

        let Some(stored) = admin.password_hash.as_deref() else {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        };

        if !password::verify(&body.password, stored)? {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        }

        drop(throttles.clear(&scope, &ip).await);

        // `sub` is the admin's own id, so first use links back to this row.
        let token = issuer
            .mint(&admin.id.to_string(), &admin.email, &admin.name, TOKEN_TTL)
            .map_err(|err| {
                // Only fails on a broken key, which is our fault, not theirs.
                // `Password` renders as a generic internal error.
                tracing::error!(error = %err, "dev token minting failed");
                AuthError::Password
            })?;

        let attrs = json!({
            "email": admin.email,
            "name": admin.name,
            "expiresIn": TOKEN_TTL.as_secs(),
        });
        let doc: Document<Value> = Document::new(resource("adminToken", admin.id, attrs))
            .with_meta(json!({ "token": token }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
