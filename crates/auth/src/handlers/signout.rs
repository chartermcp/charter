//! POST /api/auth/sign-out
//!
//! Deletes the session row (if any) and clears the signed cookie. Always
//! returns 200 — a request without a session is a no-op.
//!
//! Response (JSON:API): `{ "data": null, "meta": { "success": true } }`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::{Value, json};
use validation::Document;

use crate::cookies;
use crate::error::AuthResult;
use crate::state::AuthState;

pub(crate) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
) -> AuthResult<impl IntoResponse> {
    if let Some(token) = cookies::read_session(&jar) {
        state.sessions().delete_by_token(&token).await?;
    }
    let jar = cookies::clear_session(jar, state.config.cookie_secure);

    let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({ "success": true }));
    Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
}
