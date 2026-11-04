use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use kernel::db::{CreateInvitation, Invitations, OrgRole, Organizations};
use kernel::validation::{Document, resource};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::types::{
    bad_request, hash_token, new_invite_token, not_found, require_org_manager, server_error,
};
use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::services::mail::OrganizationInvite;
use crate::state::AppState;

const INVITE_TTL_DAYS: i64 = 7;

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match Invitations::new(state.db())
        .list_pending_for_org(org_id)
        .await
    {
        Ok(rows) => {
            let data: Vec<_> = rows
                .into_iter()
                .map(|i| {
                    resource(
                        "invitation",
                        i.id,
                        json!({
                            "orgId": i.org_id,
                            "email": i.email,
                            "orgRole": i.org_role,
                            "expiresAt": i.expires_at,
                        }),
                    )
                })
                .collect();
            Document::new(data).into_response_with(StatusCode::OK)
        }
        Err(err) => server_error(&err),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateInviteBody {
    email: String,
    role: Option<String>,
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
    Json(body): Json<CreateInviteBody>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    let email = body.email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return bad_request("a valid email is required");
    }
    let role = match body
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => OrgRole::Member,
        Some(raw) => match OrgRole::parse(raw) {
            Some(OrgRole::Owner) => return bad_request("cannot invite as owner"),
            Some(r) => r,
            None => return bad_request("role must be admin or member"),
        },
    };
    let org = match Organizations::new(state.db()).get(org_id).await {
        Ok(Some(o)) => o,
        Ok(None) => return not_found("organization"),
        Err(err) => return server_error(&err),
    };
    let token = new_invite_token();
    let token_hash = hash_token(&token);
    let expires_at = Utc::now() + Duration::days(INVITE_TTL_DAYS);
    let invite = match Invitations::new(state.db())
        .create(CreateInvitation {
            org_id,
            email: email.clone(),
            org_role: role,
            token_hash,
            invited_by: Some(principal.user().id),
            expires_at,
        })
        .await
    {
        Ok(row) => row,
        Err(err) => return server_error(&err),
    };

    let accept_url = format!(
        "{}/console/invitations/accept?token={token}",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let mailable = OrganizationInvite {
        to_email: email,
        org_name: org.name,
        org_role: role.as_str().to_owned(),
        accept_url,
        expires_at: expires_at.to_rfc3339(),
    };
    if let Err(err) = state.mailer().queue(&mailable).await {
        tracing::error!(error = %err, invitation_id = %invite.id, "failed to queue invite email");
        return server_error(&err);
    }

    let doc: Document<Value> = Document::new(resource(
        "invitation",
        invite.id,
        json!({
            "orgId": invite.org_id,
            "email": invite.email,
            "orgRole": invite.org_role,
            "expiresAt": invite.expires_at,
        }),
    ));
    doc.into_response_with(StatusCode::CREATED)
}

pub(crate) async fn revoke(
    State(state): State<AppState>,
    principal: Principal,
    Path((org_id, invitation_id)): Path<(Uuid, Uuid)>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match Invitations::new(state.db()).revoke(invitation_id).await {
        Ok(Some(row)) if row.org_id == org_id => StatusCode::NO_CONTENT.into_response(),
        Ok(_) => not_found("invitation"),
        Err(err) => server_error(&err),
    }
}

pub(crate) async fn resend(
    State(state): State<AppState>,
    principal: Principal,
    Path((org_id, invitation_id)): Path<(Uuid, Uuid)>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    let invites = Invitations::new(state.db());
    let invite = match invites.get(invitation_id).await {
        Ok(Some(row)) if row.org_id == org_id => row,
        Ok(_) => return not_found("invitation"),
        Err(err) => return server_error(&err),
    };
    if !invite.is_pending(Utc::now()) {
        return bad_request("invitation is not pending");
    }
    let org = match Organizations::new(state.db()).get(org_id).await {
        Ok(Some(o)) => o,
        Ok(None) => return not_found("organization"),
        Err(err) => return server_error(&err),
    };
    let token = new_invite_token();
    let token_hash = hash_token(&token);
    let expires_at = Utc::now() + Duration::days(INVITE_TTL_DAYS);
    match invites
        .update_token(invitation_id, &token_hash, expires_at)
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => return bad_request("invitation is not pending"),
        Err(err) => return server_error(&err),
    }
    let accept_url = format!(
        "{}/console/invitations/accept?token={token}",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let mailable = OrganizationInvite {
        to_email: invite.email.clone(),
        org_name: org.name,
        org_role: invite.org_role.clone(),
        accept_url,
        expires_at: expires_at.to_rfc3339(),
    };
    if let Err(err) = state.mailer().queue(&mailable).await {
        return server_error(&err);
    }
    StatusCode::NO_CONTENT.into_response()
}

use axum::response::IntoResponse;
