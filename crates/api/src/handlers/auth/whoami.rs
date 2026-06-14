//! `GET /api/auth/whoami` — bearer-or-cookie principal → user view. Pure
//! projection of `principal.user()`, no service method needed.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::ApiError;
use crate::middleware::authenticate::Principal;
use crate::services::auth::token::roles_of;

pub(crate) async fn handler(principal: Principal) -> Result<impl IntoResponse, ApiError> {
    let user = principal.user();

    let roles = roles_of(user);

    let attrs = json!({
        "name": user.name,
        "email": user.email,
        "emailVerified": user.email_verified,
        "role": user.role,
        "roles": roles,
    });

    let doc: Document<Value> = Document::new(resource("user", user.id, attrs));
    Ok(doc.into_response_with(StatusCode::OK))
}
