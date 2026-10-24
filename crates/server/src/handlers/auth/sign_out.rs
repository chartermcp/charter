//! `POST /api/auth/sign-out` — deletes the session row (if any), clears the
//! signed cookie, always 200. `{ "data": null, "meta": { "success": true } }`.

use axum::extract::State;
#[cfg(feature = "pro")]
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use kernel::validation::Document;
use serde_json::{Value, json};

use crate::http::JsonApiRespond;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "sign_out", "auth", async {
        let jar = end(&state, jar).await?;
        let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({ "success": true }));
        Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
    })
    .await
}

/// Delete the session named by the cookie, if it still exists, and clear it.
pub(crate) async fn end(
    state: &AppState,
    jar: SignedCookieJar,
) -> Result<SignedCookieJar, AuthError> {
    let auth = state.auth();
    if let Some(token) = cookies::read_session(&jar) {
        // Idempotent — a request without a live session is a no-op.
        auth.sessions().delete_by_token(&token).await?;
    }
    let jar = cookies::clear_session(jar, auth.config().cookie_secure);
    Ok(cookies::clear_access(jar, auth.config().cookie_secure))
}

/// Build a jar from the caller's `Cookie` header.
#[cfg(feature = "pro")]
pub(crate) fn jar_from_headers(state: &AppState, headers: &HeaderMap) -> SignedCookieJar {
    SignedCookieJar::from_headers(headers, state.auth().cookie_key())
}

/// `Set-Cookie` header values carried by `jar`.
#[cfg(feature = "pro")]
pub(crate) fn set_cookie_values(jar: SignedCookieJar) -> Vec<String> {
    jar.into_response()
        .headers()
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect()
}
