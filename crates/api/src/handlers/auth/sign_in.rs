//! POST /api/auth/sign-in/email. Returns 200 + a `Set-Cookie` session cookie.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::ApiError;
use crate::http::auth_inputs::{JsonBody, SignInRequest};
use crate::services::auth::cookies;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<SignInRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let outcome = state.auth().sign_in(&body).await?;

    let jar = cookies::set_session(
        jar,
        outcome.token.clone(),
        outcome.expires_at,
        state.auth().config.cookie_secure,
    );

    let user_id = outcome.user.id;
    let doc: Document<Value> =
        Document::new(resource("user", user_id, &outcome.user)).with_meta(json!({
            "token": outcome.token,
            "session": outcome.session,
            "redirect": false,
            "url": body.callback_url,
        }));

    Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
}
