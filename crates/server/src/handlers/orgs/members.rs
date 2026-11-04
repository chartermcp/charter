use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use kernel::db::auth::Users;
use kernel::db::{CreateMember, Members, OrgRole};
use kernel::validation::{Document, resource};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::types::{bad_request, not_found, require_org_manager, server_error};
use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::state::AppState;

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, false).await {
        return *resp;
    }
    match Members::new(state.db()).list_for_org(org_id).await {
        Ok(rows) => {
            let data: Vec<_> = rows
                .into_iter()
                .map(|m| {
                    resource(
                        "organization_member",
                        m.id,
                        json!({
                            "orgId": m.org_id,
                            "userId": m.user_id,
                            "orgRole": m.org_role,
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
pub(crate) struct AddMemberBody {
    email: String,
    role: Option<String>,
}

pub(crate) async fn add(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
    Json(body): Json<AddMemberBody>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    let role = match body
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => OrgRole::Member,
        Some(raw) => match OrgRole::parse(raw) {
            Some(r) => r,
            None => return bad_request("role must be owner, admin, or member"),
        },
    };
    let user = match Users::new(state.db())
        .find_by_email(body.email.trim())
        .await
    {
        Ok(Some(u)) => u,
        Ok(None) => return not_found("user"),
        Err(err) => return server_error(&err),
    };
    match Members::new(state.db())
        .create(CreateMember {
            org_id,
            user_id: user.id,
            org_role: role,
        })
        .await
    {
        Ok(m) => {
            let doc: Document<Value> = Document::new(resource(
                "organization_member",
                m.id,
                json!({
                    "orgId": m.org_id,
                    "userId": m.user_id,
                    "orgRole": m.org_role,
                }),
            ));
            doc.into_response_with(StatusCode::CREATED)
        }
        Err(err) => server_error(&err),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct SetRoleBody {
    role: String,
}

pub(crate) async fn set_role(
    State(state): State<AppState>,
    principal: Principal,
    Path((org_id, user_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<SetRoleBody>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    let Some(role) = OrgRole::parse(&body.role) else {
        return bad_request("role must be owner, admin, or member");
    };
    match Members::new(state.db())
        .set_role(org_id, user_id, role)
        .await
    {
        Ok(Some(m)) => {
            let doc: Document<Value> = Document::new(resource(
                "organization_member",
                m.id,
                json!({
                    "orgId": m.org_id,
                    "userId": m.user_id,
                    "orgRole": m.org_role,
                }),
            ));
            doc.into_response_with(StatusCode::OK)
        }
        Ok(None) => not_found("member"),
        Err(err) => server_error(&err),
    }
}

pub(crate) async fn remove(
    State(state): State<AppState>,
    principal: Principal,
    Path((org_id, user_id)): Path<(Uuid, Uuid)>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match Members::new(state.db()).remove(org_id, user_id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found("member"),
        Err(err) => server_error(&err),
    }
}

use axum::response::IntoResponse;
