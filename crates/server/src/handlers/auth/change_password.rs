//! `POST /api/auth/change-password`. Reuses the caller's existing session token
//! (echoed back in `meta.token`). The password policy is validated *before*
//! the auth check so a weak password surfaces as a 422 even when unauthenticated.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use serde_json::{Value, json};
use validation::{Document, Valid, resource};

use crate::handlers::auth::inputs::ChangePasswordRequest;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::password;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    Valid(body): Valid<ChangePasswordRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "change_password", "auth", async {
        let auth = state.auth();

        auth.config()
            .password_policy
            .validate(&body.new_password, "newPassword")?;

        let token = cookies::read_session(&jar).ok_or(AuthError::Unauthenticated)?;

        let session = auth
            .sessions()
            .find_by_token(&token)
            .await?
            .ok_or(AuthError::SessionExpired)?;

        if session.expires_at <= Utc::now() {
            // Best-effort cleanup; the reaper sweep catches it otherwise.
            drop(auth.sessions().delete(session.id).await);
            return Err(AuthError::SessionExpired);
        }

        let credential = auth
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
        auth.accounts()
            .update_password(session.user_id, &new_hash)
            .await?;

        if body.revoke_other_sessions.unwrap_or(false) {
            let other_sessions = auth.sessions().list_for_user(session.user_id).await?;
            for s in other_sessions {
                if s.id != session.id {
                    // Best-effort: must not fail the already-succeeded password change.
                    drop(auth.sessions().delete(s.id).await);
                }
            }
        }

        let user = auth
            .users()
            .get(session.user_id)
            .await?
            .ok_or(AuthError::Unauthenticated)?;

        let user_id = user.id;
        let doc: Document<Value> = Document::new(resource("user", user_id, &user))
            .with_meta(json!({ "token": session.token }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
