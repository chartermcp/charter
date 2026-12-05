//! `GET /api/auth/whoami` — bearer-or-cookie principal → identity view.
//!
//! Every credential resolves to a user, so `data.type` is always `user`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kernel::validation::{Document, resource};
use serde_json::{Value, json};

use crate::handlers::auth::principal::Principal;
use crate::handlers::auth::roles_of;
use crate::http::JsonApiRespond;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "whoami", "auth", async {
        Ok(whoami_document(&principal).into_response_with(StatusCode::OK))
    })
    .await
}

fn whoami_document(principal: &Principal) -> Document<Value> {
    let user = principal.user();
    Document::new(resource(
        "user",
        user.id,
        json!({
            "name": user.name,
            "email": user.email,
            "emailVerified": user.email_verified,
            "role": user.role,
            "roles": roles_of(user),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use database::db::auth::UserRow;
    use uuid::Uuid;

    use super::*;

    fn user_row() -> UserRow {
        UserRow {
            id: Uuid::new_v4(),
            name: "Ada Lovelace".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
            image: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            role: Some("user,admin".to_string()),
            banned: None,
            ban_reason: None,
            ban_expires: None,
            admin_since: None,
            token_version: 0,
        }
    }

    #[test]
    fn user_principal_reports_type_user_with_identity_fields() {
        let user = user_row();
        let principal = Principal::ApiKey { user: user.clone() };

        let doc = whoami_document(&principal);

        assert_eq!(doc.data["type"], "user");
        assert_eq!(doc.data["id"], user.id.to_string());
        assert_eq!(doc.data["attributes"]["name"], "Ada Lovelace");
        assert_eq!(doc.data["attributes"]["email"], "ada@example.com");
        assert_eq!(doc.data["attributes"]["emailVerified"], true);
        assert_eq!(doc.data["attributes"]["role"], "user,admin");
        assert_eq!(doc.data["attributes"]["roles"], json!(["user", "admin"]));
    }
}
