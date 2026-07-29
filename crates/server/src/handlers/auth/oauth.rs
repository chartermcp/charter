//! OAuth social-login handlers. Thin: they read/write the
//! `charter_oauth_state` + session cookies and emit the 302/400; the flow logic
//! lives in [`crate::services::auth::oauth::flow`].
//!
//! Ported from `crates/api/src/handlers/auth/oauth.rs`. The only changes are
//! the server's [`AuthError`] and the `AuthorizeQuery` DTO location.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::SignedCookieJar;

use crate::handlers::auth::inputs::AuthorizeQuery;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::oauth::flow::{CallbackOutcome, CallbackParams};
use crate::services::auth::oauth::state as oauth_state;
use crate::state::AppState;

/// `GET /api/auth/oauth/{provider}/authorize?callbackURL=...`
pub(crate) async fn authorize(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<AuthorizeQuery>,
) -> Result<Response, AuthError> {
    let outcome = state
        .auth()
        .oauth_authorize(&provider_param, query.callback_url.as_deref())?;

    let jar = oauth_state::set_state(jar, &outcome.state_cookie, outcome.cookie_secure);

    Ok((
        StatusCode::FOUND,
        [(header::LOCATION, outcome.location)],
        jar,
    )
        .into_response())
}

/// `GET /api/auth/oauth/{provider}/callback?code=...&state=...`
pub(crate) async fn callback(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<CallbackParams>,
) -> Result<Response, AuthError> {
    let secure = state.auth().config().cookie_secure;
    let saved = oauth_state::read_state(&jar);

    match state
        .auth()
        .oauth_callback(&provider_param, &query, saved)
        .await?
    {
        CallbackOutcome::Redirect {
            location,
            session_token,
            expires_at,
        } => {
            let jar = cookies::set_session(jar, session_token, expires_at, secure);
            let jar = oauth_state::clear_state(jar, secure);
            Ok((StatusCode::FOUND, [(header::LOCATION, location)], jar).into_response())
        }
        CallbackOutcome::Reject => {
            // Always clear the state cookie on rejection so a stale/tampered
            // state can't be replayed against a future callback.
            let jar = oauth_state::clear_state(jar, secure);
            Ok((StatusCode::BAD_REQUEST, jar).into_response())
        }
    }
}
