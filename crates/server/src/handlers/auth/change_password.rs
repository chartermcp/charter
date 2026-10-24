//! `POST /api/auth/change-password`. Reuses the caller's existing session
//! cookie. The password policy is validated *before* the auth check so a weak
//! password surfaces as a 422 even when unauthenticated. The current-password
//! check is throttled per session's user id, same as sign-in, so a stolen
//! session cookie can't brute-force it.

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use kernel::validation::{Document, resource};
use serde_json::Value;
use std::net::SocketAddr;

use crate::handlers::auth::client_ip;
use crate::handlers::auth::inputs::ChangePasswordRequest;
use crate::http::{JsonApiRespond, Valid};
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, throttle};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Valid(body): Valid<ChangePasswordRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "change_password", "auth", async {
        let auth = state.auth();
        let config = auth.config();

        config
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

        // Keyed on the session's user id (there's no email in this request):
        // a stolen session cookie must not get unlimited attempts to brute-force
        // the current password before it can rotate it and revoke other sessions.
        let scope = format!("change-password:{}", session.user_id);
        let throttles = auth.token_throttles();
        let window_cutoff = throttle::window_cutoff(Utc::now());
        let ip = client_ip(&headers, Some(peer.ip()), &config.trusted_proxies);

        throttle::check_and_throttle_both(&throttles, &scope, &ip, window_cutoff).await?;

        if !password::verify(&body.current_password, stored_hash)? {
            throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        }
        throttle::clear_both(&throttles, &scope, &ip).await;

        let new_hash = password::hash(&body.new_password)?;
        auth.accounts()
            .update_password(session.user_id, &new_hash)
            .await?;

        // Password rotation invalidates outstanding access tokens immediately.
        drop(auth.users().bump_token_version(session.user_id).await);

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
        let doc: Document<Value> = Document::new(resource("user", user_id, &user));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
