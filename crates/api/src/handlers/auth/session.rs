//! GET /api/auth/get-session — active session as a JSON:API document with the
//! user under `included`. `{ "data": null }` for anonymous/expired.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::ApiError;
use crate::services::auth::cookies;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
) -> Result<Response, ApiError> {
    let Some(token) = cookies::read_session(&jar) else {
        return Ok(empty());
    };

    let Some(view) = state.auth().get_session(&token).await? else {
        return Ok(empty());
    };

    let session_id = view.session.id;
    let user_id = view.user.id;

    let mut data = resource("session", session_id, &view.session);
    if let Value::Object(ref mut obj) = data {
        obj.insert(
            "relationships".to_owned(),
            json!({
                "user": { "data": { "type": "user", "id": user_id.to_string() } }
            }),
        );
    }

    let doc: Document<Value> =
        Document::new(data).with_included(vec![resource("user", user_id, &view.user)]);

    Ok(doc.into_response_with(StatusCode::OK))
}

/// `{ "data": null }` envelope used for anonymous / expired requests.
fn empty() -> Response {
    let doc: Document<Value> = Document::new(Value::Null);
    doc.into_response_with(StatusCode::OK)
}
