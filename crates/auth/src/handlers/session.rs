//! GET /api/auth/get-session
//!
//! Reads the signed session cookie, looks up the row, and returns the active
//! session as a JSON:API document with the user under `included`.
//!
//! Response 200 (active session):
//! ```json
//! {
//!   "data": {
//!     "type": "session",
//!     "id": "<uuid>",
//!     "attributes": { ... },
//!     "relationships": { "user": { "data": { "type": "user", "id": "..." } } }
//!   },
//!   "included": [{ "type": "user", "id": "...", "attributes": { ... } }]
//! }
//! ```
//! Response 200 (no session): `{ "data": null }`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::cookies;
use crate::error::AuthResult;
use crate::state::AuthState;

pub(crate) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
) -> AuthResult<Response> {
    let Some(token) = cookies::read_session(&jar) else {
        return Ok(empty());
    };

    let session = state.sessions().find_by_token(&token).await?;
    let Some(session) = session else {
        return Ok(empty());
    };

    if session.expires_at <= Utc::now() {
        // Best-effort cleanup; don't fail the request on a delete error.
        drop(state.sessions().delete(session.id).await);
        return Ok(empty());
    }

    let user = state.users().get(session.user_id).await?;
    let Some(user) = user else {
        return Ok(empty());
    };

    let session_id = session.id;
    let user_id = user.id;

    let mut data = resource("session", session_id, &session);
    if let Value::Object(ref mut obj) = data {
        obj.insert(
            "relationships".to_owned(),
            json!({
                "user": { "data": { "type": "user", "id": user_id.to_string() } }
            }),
        );
    }

    let doc: Document<Value> =
        Document::new(data).with_included(vec![resource("user", user_id, &user)]);

    Ok(doc.into_response_with(StatusCode::OK))
}

/// `{ "data": null }` envelope used for anonymous / expired requests.
fn empty() -> Response {
    let doc: Document<Value> = Document::new(Value::Null);
    doc.into_response_with(StatusCode::OK)
}
