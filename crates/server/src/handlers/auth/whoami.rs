//! `GET /api/auth/whoami` — bearer-or-cookie principal → user view. Pure
//! projection of `principal.user()`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::auth::principal::Principal;
use crate::handlers::auth::roles_of;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "whoami", "auth", async {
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
    })
    .await
}
