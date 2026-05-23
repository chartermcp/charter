//! GET /api/auth/get-session
//!
//! Reads the signed session cookie, looks up the row, and returns
//! `{ user, session }`. Returns 200 with `null` body (per Better Auth
//! convention) when there's no session — clients distinguish "anonymous"
//! from "errored" without a 401.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use serde_json::{Value, json};

use crate::cookies;
use crate::error::AuthResult;
use crate::state::AuthState;

pub async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
) -> AuthResult<impl IntoResponse> {
    let Some(token) = cookies::read_session(&jar) else {
        return Ok((StatusCode::OK, Json(Value::Null)));
    };

    let session = state.sessions().find_by_token(&token).await?;
    let Some(session) = session else {
        return Ok((StatusCode::OK, Json(Value::Null)));
    };

    if session.expires_at <= Utc::now() {
        // Best-effort cleanup; don't fail the request on a delete error.
        let _ = state.sessions().delete(session.id).await;
        return Ok((StatusCode::OK, Json(Value::Null)));
    }

    let user = state.users().get(session.user_id).await?;
    let Some(user) = user else {
        return Ok((StatusCode::OK, Json(Value::Null)));
    };

    Ok((
        StatusCode::OK,
        Json(json!({
            "user": user,
            "session": session,
        })),
    ))
}
