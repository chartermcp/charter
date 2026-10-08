//! OAuth social-login handlers: read/write the `charter_oauth_state` + session
//! cookies and emit the 302/400; flow logic lives in [`crate::services::auth::oauth::flow`].

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{PrivateCookieJar, SignedCookieJar};

use crate::handlers::auth::inputs::AuthorizeQuery;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::oauth::flow::{CallbackOutcome, CallbackParams};
use crate::services::auth::oauth::state as oauth_state;
use crate::state::AppState;

/// `GET /api/auth/oauth/{provider}/authorize?callbackURL=...`
pub(crate) async fn authorize(
    State(state): State<AppState>,
    state_jar: PrivateCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<AuthorizeQuery>,
) -> Result<Response, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "authorize", "auth.oauth", async {
        let outcome = state
            .auth()
            .oauth_authorize(&provider_param, query.callback_url.as_deref())?;

        let state_jar =
            oauth_state::set_state(state_jar, &outcome.state_cookie, outcome.cookie_secure);

        Ok((
            StatusCode::FOUND,
            [(header::LOCATION, outcome.location)],
            state_jar,
        )
            .into_response())
    })
    .await
}

/// `GET /api/auth/oauth/{provider}/callback?code=...&state=...`
pub(crate) async fn callback(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    state_jar: PrivateCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<CallbackParams>,
) -> Result<Response, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "callback", "auth.oauth", async {
        let secure = state.auth().config().cookie_secure;
        let saved = oauth_state::read_state(&state_jar);

        match state
            .auth()
            .oauth_callback(&provider_param, &query, saved)
            .await?
        {
            CallbackOutcome::Redirect {
                location,
                session_token,
                expires_at,
                access_token,
                access_expires_at,
            } => {
                let jar = cookies::set_session(jar, session_token, expires_at, secure);
                let jar = cookies::set_access(jar, access_token, access_expires_at, secure);
                let state_jar = oauth_state::clear_state(state_jar, secure);
                Ok((
                    StatusCode::FOUND,
                    [(header::LOCATION, location)],
                    jar,
                    state_jar,
                )
                    .into_response())
            }
            CallbackOutcome::Reject => {
                // Clear the state cookie so it can't be replayed against a future callback.
                let state_jar = oauth_state::clear_state(state_jar, secure);
                Ok((StatusCode::BAD_REQUEST, state_jar).into_response())
            }
        }
    })
    .await
}
