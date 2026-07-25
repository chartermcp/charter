//! `GET /api/auth/whoami` — bearer-or-cookie principal → user view. Pure
//! projection of `principal.user()`.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::auth::principal::Principal;
use crate::handlers::auth::roles_of;
use crate::services::auth::error::AuthError;

pub(crate) async fn handler(principal: Principal) -> Result<impl IntoResponse, AuthError> {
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
