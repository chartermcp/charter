//! `GET /api/auth/get-session` — active session as a JSON:API document with the
//! user under `included`. `{ "data": null }` for anonymous/expired.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use kernel::validation::{Document, resource};
use serde_json::{Value, json};

use crate::http::JsonApiRespond;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
) -> Result<Response, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "session", "auth", async {
        let Some(token) = cookies::read_session(&jar) else {
            return Ok(empty());
        };

        let auth = state.auth();

        let Some(session) = auth.sessions().find_by_token(&token).await? else {
            return Ok(empty());
        };

        if session.expires_at <= Utc::now() {
            // Best-effort cleanup; don't fail the request on a delete error.
            drop(auth.sessions().delete(session.id).await);
            return Ok(empty());
        }

        let Some(user) = auth.users().get(session.user_id).await? else {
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
    })
    .await
}

/// `{ "data": null }` envelope used for anonymous / expired requests.
fn empty() -> Response {
    let doc: Document<Value> = Document::new(Value::Null);
    doc.into_response_with(StatusCode::OK)
}
