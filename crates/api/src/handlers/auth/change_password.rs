//! POST /api/auth/change-password. Reuses the caller's existing session token
//! (does not mint a new one); echoes it back in `meta.token`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::ApiError;
use crate::http::auth_inputs::{ChangePasswordRequest, JsonBody};
use crate::services::auth::cookies;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<ChangePasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let token = cookies::read_session(&jar);

    let outcome = state
        .auth()
        .change_password(token.as_deref(), &body)
        .await?;

    let user_id = outcome.user.id;
    let doc: Document<Value> = Document::new(resource("user", user_id, &outcome.user))
        .with_meta(json!({ "token": outcome.token }));
    Ok(doc.into_response_with(StatusCode::OK))
}
