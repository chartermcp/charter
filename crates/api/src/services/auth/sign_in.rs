//! `AuthService::sign_in` — password sign-in business logic.
//!
//! 401 `INVALID_CREDENTIALS` for unknown email OR bad password (no
//! enumeration).

use chrono::{DateTime, Utc};
use db::auth::{CreateSession, SessionRow, UserRow};

use crate::error::ApiError;
use crate::http::auth_inputs::SignInRequest;
use crate::services::auth::{AuthService, password, tokens};

/// Everything the sign-in handler needs to render the 200 response + session
/// cookie.
pub(crate) struct SignInOutcome {
    pub(crate) user: UserRow,
    pub(crate) session: SessionRow,
    pub(crate) token: String,
    pub(crate) expires_at: DateTime<Utc>,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    pub(crate) async fn sign_in(&self, body: &SignInRequest) -> Result<SignInOutcome, ApiError> {
        let state = &self.auth;
        if !state.config.email_password_enabled {
            return Err(ApiError::AuthForbidden);
        }

        let email = body.email.trim().to_lowercase();
        let Some(user) = state.users().find_by_email(&email).await? else {
            return Err(ApiError::InvalidCredentials);
        };

        if state.config.require_email_verification && !user.email_verified {
            return Err(ApiError::InvalidCredentials);
        }

        let Some(credential) = state.accounts().find_credential(user.id).await? else {
            return Err(ApiError::InvalidCredentials);
        };
        let Some(stored_hash) = credential.password.as_deref() else {
            return Err(ApiError::InvalidCredentials);
        };

        if !password::verify(&body.password, stored_hash)? {
            return Err(ApiError::InvalidCredentials);
        }

        let token = tokens::random_session_token();
        let ttl = if matches!(body.remember_me, Some(false)) {
            chrono::Duration::hours(24)
        } else {
            // session_ttl is sourced from `SESSION_TTL_SECONDS` (u64 seconds);
            // the `chrono::Duration` conversion only fails for values exceeding
            // i64 milliseconds — astronomically large and not reachable from
            // config.
            #[allow(clippy::expect_used)]
            chrono::Duration::from_std(state.config.session_ttl)
                .expect("session_ttl fits in chrono::Duration")
        };
        let expires_at = Utc::now() + ttl;

        let session = state
            .sessions()
            .create(CreateSession {
                user_id: user.id,
                token: token.clone(),
                expires_at,
                ip_address: None,
                user_agent: None,
            })
            .await?;

        Ok(SignInOutcome {
            user,
            session,
            token,
            expires_at,
        })
    }
}
