//! Org-scoped OIDC authorize/callback for Pro SSO.

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{PrivateCookieJar, SignedCookieJar};

use crate::handlers::orgs::error::OrgError;
use crate::services::auth::cookies;
use crate::services::auth::oauth::state as oauth_state;
use crate::services::orgs::sso::flow as sso_flow;
use crate::services::orgs::sso::flow::{
    AuthorizeQuery, CallbackOutcome, CallbackQuery, SsoFlowError,
};

fn map_sso_err(err: SsoFlowError) -> OrgError {
    match err {
        SsoFlowError::BadRequest(msg) => OrgError::BadRequest(msg),
        SsoFlowError::Database(e) => OrgError::Database(e),
        SsoFlowError::Internal(msg) => OrgError::Internal(msg),
    }
}
use crate::state::AppState;

pub(crate) async fn authorize(
    State(state): State<AppState>,
    state_jar: PrivateCookieJar,
    Query(query): Query<AuthorizeQuery>,
) -> Result<Response, OrgError> {
    let outcome = sso_flow::authorize(&state, &query)
        .await
        .map_err(map_sso_err)?;
    let state_jar = oauth_state::set_state(state_jar, &outcome.state_cookie, outcome.cookie_secure);
    Ok((
        StatusCode::FOUND,
        [(header::LOCATION, outcome.location)],
        state_jar,
    )
        .into_response())
}

pub(crate) async fn callback(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    state_jar: PrivateCookieJar,
    Query(query): Query<CallbackQuery>,
) -> Result<Response, OrgError> {
    let secure = state.auth().config().cookie_secure;
    let saved = oauth_state::read_state(&state_jar);

    match sso_flow::callback(&state, &query, saved)
        .await
        .map_err(map_sso_err)?
    {
        CallbackOutcome::Redirect {
            location,
            session_token,
            expires_at,
        } => {
            let jar = cookies::set_session(jar, session_token, expires_at, secure);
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
            let state_jar = oauth_state::clear_state(state_jar, secure);
            Ok((StatusCode::BAD_REQUEST, state_jar).into_response())
        }
    }
}
