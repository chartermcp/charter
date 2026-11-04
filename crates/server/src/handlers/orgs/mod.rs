//! Platform organization HTTP API (`/api/orgs/*`), Pro only.

mod accept;
mod invitations;
mod members;
mod sso;
mod sso_login;
mod types;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post};
use kernel::db::{CreateOrganization, Organizations, UpdateOrganization};
use kernel::validation::{Document, ErrorDocument, codes, resource};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::pro_features::ProFeatures;
use crate::state::AppState;

pub(crate) use types::{
    forbidden, hash_token, new_invite_token, not_found, require_org_manager, server_error, slugify,
};

/// Build the orgs router. Caller nests under `/api/orgs` when organizations are on.
pub(crate) fn router(features: ProFeatures) -> Router<AppState> {
    let mut router = Router::new()
        .route("/", get(list_orgs).post(create_org))
        .route(
            "/{org_id}",
            get(get_org).patch(update_org).delete(delete_org),
        )
        .route("/{org_id}/members", get(members::list).post(members::add))
        .route(
            "/{org_id}/members/{user_id}",
            patch(members::set_role).delete(members::remove),
        );

    if features.invitations {
        router = router
            .route(
                "/{org_id}/invitations",
                get(invitations::list).post(invitations::create),
            )
            .route(
                "/{org_id}/invitations/{invitation_id}",
                delete(invitations::revoke),
            )
            .route(
                "/{org_id}/invitations/{invitation_id}/resend",
                post(invitations::resend),
            )
            .route("/invitations/accept", post(accept::handler));
    }

    if features.sso {
        router = router
            .route(
                "/{org_id}/sso",
                get(sso::get).put(sso::upsert).delete(sso::delete),
            )
            .route("/sso/authorize", get(sso_login::authorize))
            .route("/sso/callback", get(sso_login::callback));
    }

    router
}

async fn list_orgs(
    State(state): State<AppState>,
    principal: Principal,
) -> axum::response::Response {
    if !principal.user().is_admin() {
        return forbidden("only operators can list all organizations");
    }
    match Organizations::new(state.db()).list(100, 0).await {
        Ok(rows) => {
            let data: Vec<_> = rows
                .into_iter()
                .map(|o| {
                    resource(
                        "organization",
                        o.id,
                        json!({ "name": o.name, "slug": o.slug }),
                    )
                })
                .collect();
            Document::new(data).into_response_with(StatusCode::OK)
        }
        Err(err) => server_error(&err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateOrgBody {
    name: String,
    slug: Option<String>,
}

async fn create_org(
    State(state): State<AppState>,
    principal: Principal,
    Json(body): Json<CreateOrgBody>,
) -> axum::response::Response {
    if !principal.user().is_admin() {
        return forbidden("only operators can create organizations");
    }
    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return ErrorDocument::single(
            StatusCode::BAD_REQUEST.as_u16(),
            codes::VALIDATION_ERROR,
            "Validation Error",
            "name is required",
        )
        .into_response_with(StatusCode::BAD_REQUEST);
    }
    let slug = body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| slugify(&name), str::to_owned);
    match Organizations::new(state.db())
        .create(CreateOrganization {
            name: name.clone(),
            slug: slug.clone(),
        })
        .await
    {
        Ok(org) => {
            // Creator becomes owner.
            if let Err(err) = kernel::db::Members::new(state.db())
                .create(kernel::db::CreateMember {
                    org_id: org.id,
                    user_id: principal.user().id,
                    org_role: kernel::db::OrgRole::Owner,
                })
                .await
            {
                tracing::warn!(error = %err, "failed to add creator as org owner");
            }
            let doc: Document<Value> = Document::new(resource(
                "organization",
                org.id,
                json!({ "name": org.name, "slug": org.slug }),
            ));
            doc.into_response_with(StatusCode::CREATED)
        }
        Err(err) => server_error(&err),
    }
}

async fn get_org(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, false).await {
        return *resp;
    }
    match Organizations::new(state.db()).get(org_id).await {
        Ok(Some(org)) => {
            let doc: Document<Value> = Document::new(resource(
                "organization",
                org.id,
                json!({ "name": org.name, "slug": org.slug }),
            ));
            doc.into_response_with(StatusCode::OK)
        }
        Ok(None) => not_found("organization"),
        Err(err) => server_error(&err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateOrgBody {
    name: Option<String>,
    slug: Option<String>,
}

async fn update_org(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpdateOrgBody>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match Organizations::new(state.db())
        .update(
            org_id,
            UpdateOrganization {
                name: body
                    .name
                    .map(|n| n.trim().to_owned())
                    .filter(|n| !n.is_empty()),
                slug: body
                    .slug
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
            },
        )
        .await
    {
        Ok(Some(org)) => {
            let doc: Document<Value> = Document::new(resource(
                "organization",
                org.id,
                json!({ "name": org.name, "slug": org.slug }),
            ));
            doc.into_response_with(StatusCode::OK)
        }
        Ok(None) => not_found("organization"),
        Err(err) => server_error(&err),
    }
}

async fn delete_org(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if !principal.user().is_admin() {
        return forbidden("only operators can delete organizations");
    }
    match Organizations::new(state.db()).delete(org_id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found("organization"),
        Err(err) => server_error(&err),
    }
}
