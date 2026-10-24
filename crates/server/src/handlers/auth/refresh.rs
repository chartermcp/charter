//! `POST /api/auth/refresh` — exchange the opaque session cookie for a fresh
//! PASETO access token (and access cookie).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use kernel::validation::Document;
use serde_json::{Value, json};

use crate::http::JsonApiRespond;
use crate::services::auth::access_token::mint_session_access;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "refresh", "auth", async {
        let auth = state.auth();
        let token = cookies::read_session(&jar).ok_or(AuthError::Unauthenticated)?;

        let session = auth
            .sessions()
            .find_by_token(&token)
            .await?
            .ok_or(AuthError::SessionExpired)?;

        if session.expires_at <= Utc::now() {
            drop(auth.sessions().delete(session.id).await);
            return Err(AuthError::SessionExpired);
        }

        let user = auth
            .users()
            .get(session.user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;

        if user.is_actively_banned() {
            auth.cache.invalidate_by_user_id(user.id).await;
            return Err(AuthError::Forbidden);
        }

        let (access, expires_at) = mint_session_access(auth, &user, &session)?;
        let jar = cookies::set_access(jar, access.clone(), expires_at, auth.config().cookie_secure);

        let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({
            "accessToken": access,
            "tokenType": "Bearer",
            "expiresAt": expires_at,
        }));
        Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
    })
    .await
}
