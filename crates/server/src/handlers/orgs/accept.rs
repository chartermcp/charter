use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::Utc;
use kernel::db::auth::{Accounts, CreateAccount, CreateUser, Users};
use kernel::db::{CreateMember, Invitations, Members, OrgRole};
use kernel::validation::{Document, resource};
use serde::Deserialize;
use serde_json::{Value, json};

use super::types::{bad_request, hash_token, not_found, server_error};
use crate::http::JsonApiRespond;
use crate::services::auth::password;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct AcceptBody {
    token: String,
    name: Option<String>,
    password: Option<String>,
}

pub(crate) async fn handler(
    State(state): State<AppState>,
    Json(body): Json<AcceptBody>,
) -> axum::response::Response {
    let token = body.token.trim();
    if token.is_empty() {
        return bad_request("token is required");
    }
    let token_hash = hash_token(token);
    let invites = Invitations::new(state.db());
    let invite = match invites.find_by_token_hash(&token_hash).await {
        Ok(Some(row)) => row,
        Ok(None) => return not_found("invitation"),
        Err(err) => return server_error(&err),
    };
    if !invite.is_pending(Utc::now()) {
        return bad_request("invitation is expired, revoked, or already accepted");
    }
    let role = invite.role().unwrap_or(OrgRole::Member);

    let users = Users::new(state.db());
    let existing = match users.find_by_email(&invite.email).await {
        Ok(u) => u,
        Err(err) => return server_error(&err),
    };

    let user = if let Some(user) = existing {
        user
    } else {
        let wants_password = body
            .password
            .as_deref()
            .map(str::trim)
            .is_some_and(|p| !p.is_empty());
        if wants_password && !state.auth().config().password_policy.signup_enabled {
            return bad_request("password signup is disabled");
        }
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || invite.email.split('@').next().unwrap_or("user").to_owned(),
                str::to_owned,
            );
        let created = match users
            .create(CreateUser {
                name,
                email: invite.email.clone(),
                email_verified: Some(true),
                image: None,
                role: Some(state.auth().config().default_role.clone()),
            })
            .await
        {
            Ok(u) => u,
            Err(err) => return server_error(&err),
        };
        if let Some(pwd) = body
            .password
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let hash = match password::hash(pwd) {
                Ok(h) => h,
                Err(err) => return bad_request(&err.to_string()),
            };
            if let Err(err) = Accounts::new(state.db())
                .create(CreateAccount {
                    user_id: created.id,
                    account_id: created.id.to_string(),
                    provider_id: "credential".to_owned(),
                    password: Some(hash),
                    access_token: None,
                    refresh_token: None,
                    id_token: None,
                    access_token_expires_at: None,
                    refresh_token_expires_at: None,
                    scope: None,
                })
                .await
            {
                return server_error(&err);
            }
        }
        created
    };

    if Members::new(state.db())
        .get(invite.org_id, user.id)
        .await
        .ok()
        .flatten()
        .is_none()
        && let Err(err) = Members::new(state.db())
            .create(CreateMember {
                org_id: invite.org_id,
                user_id: user.id,
                org_role: role,
            })
            .await
    {
        return server_error(&err);
    }

    if let Err(err) = invites.mark_accepted(invite.id).await {
        return server_error(&err);
    }

    let doc: Document<Value> = Document::new(resource(
        "invitation",
        invite.id,
        json!({
            "orgId": invite.org_id,
            "email": invite.email,
            "orgRole": role.as_str(),
            "userId": user.id,
            "accepted": true,
        }),
    ));
    doc.into_response_with(StatusCode::OK)
}
