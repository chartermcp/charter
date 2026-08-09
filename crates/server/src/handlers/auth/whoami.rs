//! `GET /api/auth/whoami` — bearer-or-cookie principal → identity view.
//!
//! The `data.type` discriminates: `user` for a human (session or user-owned
//! key), `serviceAccount` for a machine identity. A service account has no
//! email or verification state, so those fields are absent rather than null.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::auth::principal::{KeyOwner, Principal};
use crate::handlers::auth::roles_of;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "whoami", "auth", async {
        let doc: Document<Value> = match &principal {
            Principal::Session { user, .. }
            | Principal::ApiKey {
                owner: KeyOwner::User(user),
                ..
            } => Document::new(resource(
                "user",
                user.id,
                json!({
                    "name": user.name,
                    "email": user.email,
                    "emailVerified": user.email_verified,
                    "role": user.role,
                    "roles": roles_of(user),
                }),
            )),
            Principal::ApiKey {
                owner: KeyOwner::ServiceAccount(account),
                ..
            } => Document::new(resource(
                "serviceAccount",
                account.id,
                json!({
                    "name": account.name,
                    "description": account.description,
                    "role": account.role,
                    "roles": [account.role],
                }),
            )),
        };

        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
