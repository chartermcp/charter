//! `GET /api/auth/whoami` — bearer-or-cookie principal → user view.
//!
//! Response 200 (JSON:API):
//! ```json
//! {
//!   "data": {
//!     "type": "user",
//!     "id": "<uuid>",
//!     "attributes": {
//!       "name": "...",
//!       "email": "...",
//!       "emailVerified": false,
//!       "role": "user",
//!       "roles": ["user"]
//!     }
//!   }
//! }
//! ```

use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::error::AuthResult;
use crate::middleware::Principal;

pub(crate) async fn handler(principal: Principal) -> AuthResult<impl IntoResponse> {
    let user = principal.user();

    let roles: Vec<&str> = user
        .role
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect()
        })
        .unwrap_or_default();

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
