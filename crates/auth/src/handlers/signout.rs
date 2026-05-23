//! POST /api/auth/sign-out
//!
//! Deletes the session row (if any) and clears the signed cookie. Always
//! returns 200 — a request without a session is a no-op.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::json;

use crate::cookies;
use crate::error::AuthResult;
use crate::state::AuthState;

pub async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
) -> AuthResult<impl IntoResponse> {
    if let Some(token) = cookies::read_session(&jar) {
        state.sessions().delete_by_token(&token).await?;
    }
    let jar = cookies::clear_session(jar, state.config.cookie_secure);
    Ok((StatusCode::OK, jar, Json(json!({ "success": true }))))
}
