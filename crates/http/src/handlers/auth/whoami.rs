//! `GET` / `PATCH /api/auth/whoami` — bearer-or-cookie principal → identity view.
//!
//! Every credential resolves to a user, so `data.type` is always `user`.
//! `PATCH` updates the display name only and returns the same whoami body.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use database::db::auth::{UpdateUser, UserRow};
use kernel::validation::{Document, resource};
use serde_json::{Value, json};

use crate::handlers::auth::inputs::UpdateWhoamiRequest;
use crate::handlers::auth::principal::Principal;
use crate::handlers::auth::roles_of;
use crate::http::{JsonApiRespond, Valid};
use crate::services::auth::error::AuthError;
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "whoami", "auth", async {
        Ok(whoami_document(principal.user()).into_response_with(StatusCode::OK))
    })
    .await
}

pub(crate) async fn update(
    State(state): State<AppState>,
    principal: Principal,
    Valid(body): Valid<UpdateWhoamiRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "update_whoami", "auth", async {
        let auth = state.auth();
        let user = principal.user();
        let name = body.name.trim().to_owned();

        let updated = auth
            .users()
            .update(
                user.id,
                UpdateUser {
                    name: Some(name),
                    ..UpdateUser::default()
                },
            )
            .await?
            .ok_or(AuthError::Unauthenticated)?;

        auth.cache.invalidate_by_user_id(updated.id).await;

        database::ledger::Activity::new(
            state.ledger(),
            database::ledger::Entity {
                kind: if updated.is_admin() {
                    "admin".to_owned()
                } else {
                    "user".to_owned()
                },
                id: updated.id.to_string(),
                label: Some(updated.name.clone()),
            },
            "http",
        )
        .record(
            "user.updated",
            database::ledger::Entity {
                kind: "user".to_owned(),
                id: updated.id.to_string(),
                label: Some(updated.email.clone()),
            },
            json!({
                "after": {
                    "id": updated.id,
                    "email": updated.email,
                    "name": updated.name,
                    "role": updated.role,
                    "banned": updated.banned,
                }
            }),
        )
        .await;

        Ok(whoami_document(&updated).into_response_with(StatusCode::OK))
    })
    .await
}

fn whoami_document(user: &UserRow) -> Document<Value> {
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

        let doc = whoami_document(&user);

        assert_eq!(doc.data["type"], "user");
        assert_eq!(doc.data["id"], user.id.to_string());
        assert_eq!(doc.data["attributes"]["name"], "Ada Lovelace");
        assert_eq!(doc.data["attributes"]["email"], "ada@example.com");
        assert_eq!(doc.data["attributes"]["emailVerified"], true);
        assert_eq!(doc.data["attributes"]["role"], "user,admin");
        assert_eq!(doc.data["attributes"]["roles"], json!(["user", "admin"]));
    }
}
