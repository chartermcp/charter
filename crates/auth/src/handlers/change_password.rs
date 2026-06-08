//! POST /api/auth/change-password
//!
//! Body: `{ currentPassword, newPassword, revokeOtherSessions? }`
//!
//! `newPassword` is checked against the configured `credentials::PasswordPolicy`;
//! a non-compliant password yields a `422` listing every failed rule at once.
//!
//! Response (JSON:API):
//! ```json
//! {
//!   "data": { "type": "user", "id": "<uuid>", "attributes": { ... } },
//!   "meta": { "token": "..." }
//! }
//! ```

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::cookies;
use crate::error::{AuthError, AuthResult};
use crate::extract::JsonBody;
use crate::password;
use crate::state::AuthState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
    #[serde(default)]
    pub revoke_other_sessions: Option<bool>,
}

pub(crate) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<ChangePasswordRequest>,
) -> AuthResult<impl IntoResponse> {
    state
        .config
        .password_policy
        .validate(&body.new_password, "newPassword")?;

    let token = cookies::read_session(&jar).ok_or(AuthError::Unauthenticated)?;

    let session = state
        .sessions()
        .find_by_token(&token)
        .await?
        .ok_or(AuthError::SessionExpired)?;

    if session.expires_at <= Utc::now() {
        // Best-effort cleanup of an already-expired session; failure here is
        // harmless — the next reaper sweep will catch it.
        drop(state.sessions().delete(session.id).await);
        return Err(AuthError::SessionExpired);
    }

    let credential = state
        .accounts()
        .find_credential(session.user_id)
        .await?
        .ok_or(AuthError::InvalidCredentials)?;
    let stored_hash = credential
        .password
        .as_deref()
        .ok_or(AuthError::InvalidCredentials)?;

    if !password::verify(&body.current_password, stored_hash)? {
        return Err(AuthError::InvalidCredentials);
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
                // care, and a transient DB error shouldn't fail the password
                // change that already succeeded above.
                drop(state.sessions().delete(s.id).await);
            }
        }
    }

    let user = state
        .users()
        .get(session.user_id)
        .await?
        .ok_or(AuthError::Unauthenticated)?;

    let user_id = user.id;
    let doc: Document<Value> = Document::new(resource("user", user_id, &user))
        .with_meta(json!({ "token": session.token }));
    Ok(doc.into_response_with(StatusCode::OK))
}
