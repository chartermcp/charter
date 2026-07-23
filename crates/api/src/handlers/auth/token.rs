//! `POST /api/auth/token` — exchange `(email, password)` for a fresh Charter
//! API key. 200 on success; 429 + `Retry-After` when throttled.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::ApiError;
use crate::http::auth_inputs::{JsonBody, TokenRequest};
use crate::services::auth::token::{client_ip, roles_of};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    JsonBody(body): JsonBody<TokenRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let ip = client_ip(&headers);
    let outcome = state.auth().issue_token(&ip, &body).await?;

    let row = outcome.row;
    let user = outcome.user;
    let roles = roles_of(&user);

    let key_attrs = json!({
        "name": row.name,
        "prefix": row.prefix,
        "start": row.start,
    });

    let doc: Document<Value> =
        Document::new(resource("apiKey", row.id, key_attrs)).with_meta(json!({
            "token": outcome.plaintext,
            "user": {
                "id": user.id,
                "email": user.email,
                "name": user.name,
                "emailVerified": user.email_verified,
                "role": user.role,
                "roles": roles,
            },
        }));
    Ok(doc.into_response_with(StatusCode::OK))
}
