//! `POST /v1/metadata/setup` — one-shot install handler. Thin adapter over
//! [`InstallService`](crate::services::install::InstallService).
//!
//! Bootstraps a fresh instance: verifies a short-lived console-issued `EdDSA`
//! JWT (or a static setup token), creates the first admin user (+ credential
//! account + API key), and stamps the `setup` table — which is what opens the
//! `require_setup` gate for subsequent requests. The heavy lifting lives in the
//! service; this handler only extracts the request and formats the 201 response.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::json;
use validation::{Document, resource};

use crate::services::install::InstallError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, InstallError> {
    let (user, token) = state.installer().install(&headers, &body).await?;

    // Return the new admin plus the plaintext token (shown exactly once).
    let doc = Document::new(resource("user", user.id, &user)).with_meta(json!({ "token": token }));
    Ok(doc.into_response_with(StatusCode::CREATED))
}
