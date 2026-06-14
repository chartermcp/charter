//! `AuthService::change_password` — password-change business logic.
//!
//! Reuses the caller's existing session token (does NOT mint a new session);
//! `revoke_other_sessions` keeps the caller's session and deletes the rest.

use chrono::Utc;
use db::auth::UserRow;

use crate::error::ApiError;
use crate::http::auth_inputs::ChangePasswordRequest;
use crate::services::auth::{AuthService, password};

/// Result of a successful password change. `token` is the *existing* session
/// token, echoed back unchanged.
pub(crate) struct ChangePasswordOutcome {
    pub(crate) user: UserRow,
    pub(crate) token: String,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    /// `token` is the caller's current signed-cookie session token, if any.
    /// The password policy is validated *before* the auth check so a weak new
    /// password surfaces as a 422 even for an unauthenticated request (matching
    /// the original handler's ordering).
    pub(crate) async fn change_password(
        &self,
        token: Option<&str>,
        body: &ChangePasswordRequest,
    ) -> Result<ChangePasswordOutcome, ApiError> {
        let state = &self.auth;

        state
            .config
            .password_policy
            .validate(&body.new_password, "newPassword")?;

        let token = token.ok_or(ApiError::Unauthenticated)?;

        let session = state
            .sessions()
            .find_by_token(token)
            .await?
            .ok_or(ApiError::SessionExpired)?;

        if session.expires_at <= Utc::now() {
            // Best-effort cleanup of an already-expired session; failure here
            // is harmless — the next reaper sweep will catch it.
            drop(state.sessions().delete(session.id).await);
            return Err(ApiError::SessionExpired);
        }

        let credential = state
            .accounts()
            .find_credential(session.user_id)
            .await?
            .ok_or(ApiError::InvalidCredentials)?;
        let stored_hash = credential
            .password
            .as_deref()
            .ok_or(ApiError::InvalidCredentials)?;

        if !password::verify(&body.current_password, stored_hash)? {
            return Err(ApiError::InvalidCredentials);
        }

        let new_hash = password::hash(&body.new_password)?;
        state
            .accounts()
            .update_password(session.user_id, &new_hash)
            .await?;

        if body.revoke_other_sessions.unwrap_or(false) {
            let other_sessions = state.sessions().list_for_user(session.user_id).await?;
            for s in other_sessions {
                if s.id != session.id {
                    // Best-effort revoke: if the row already vanished we don't
                    // care, and a transient DB error shouldn't fail the
                    // password change that already succeeded above.
                    drop(state.sessions().delete(s.id).await);
                }
            }
        }

        let user = state
            .users()
            .get(session.user_id)
            .await?
            .ok_or(ApiError::Unauthenticated)?;

        Ok(ChangePasswordOutcome {
            user,
            token: session.token,
        })
    }
}
