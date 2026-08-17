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
        Ok(whoami_document(&principal).into_response_with(StatusCode::OK))
    })
    .await
}

/// Build the `whoami` response body for either kind of principal. A service
/// account has no email or verification state, so those keys are absent
/// rather than null.
fn whoami_document(principal: &Principal) -> Document<Value> {
    match principal {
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
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::auth::{ServiceAccountRow, UserRow};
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
        }
    }

    fn service_account_row() -> ServiceAccountRow {
        ServiceAccountRow {
            id: Uuid::new_v4(),
            name: "ci".to_string(),
            description: Some("continuous integration".to_string()),
            role: "agent".to_string(),
            disabled: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn user_principal_reports_type_user_with_identity_fields() {
        let user = user_row();
        let principal = Principal::ApiKey {
            owner: KeyOwner::User(user.clone()),
        };

        let doc = whoami_document(&principal);

        assert_eq!(doc.data["type"], "user");
        assert_eq!(doc.data["id"], user.id.to_string());
        assert_eq!(doc.data["attributes"]["name"], "Ada Lovelace");
        assert_eq!(doc.data["attributes"]["email"], "ada@example.com");
        assert_eq!(doc.data["attributes"]["emailVerified"], true);
        assert_eq!(doc.data["attributes"]["role"], "user,admin");
        assert_eq!(doc.data["attributes"]["roles"], json!(["user", "admin"]));
    }

    #[test]
    fn service_account_principal_reports_type_service_account_with_no_email() {
        let account = service_account_row();
        let principal = Principal::ApiKey {
            owner: KeyOwner::ServiceAccount(account.clone()),
        };

        let doc = whoami_document(&principal);

        assert_eq!(doc.data["type"], "serviceAccount");
        assert_eq!(doc.data["id"], account.id.to_string());
        assert_eq!(doc.data["attributes"]["name"], "ci");
        assert_eq!(
            doc.data["attributes"]["description"],
            "continuous integration"
        );
        assert_eq!(doc.data["attributes"]["role"], "agent");
        assert_eq!(doc.data["attributes"]["roles"], json!(["agent"]));
        assert!(
            doc.data["attributes"].get("email").is_none(),
            "a service account has no email key"
        );
        assert!(
            doc.data["attributes"].get("emailVerified").is_none(),
            "a service account has no emailVerified key"
        );
    }
}
