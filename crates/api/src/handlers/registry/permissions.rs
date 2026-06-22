//! `/v1/metadata/permissions` CRUD. Thin adapters over
//! [`PermissionService`](crate::services::permission::PermissionService):
//! extract the request, call the service, and format the JSON:API response.

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use ledger::Actor;
use serde::Deserialize;
use uuid::Uuid;
use validation::Valid;

use crate::error::ApiError;
use crate::http::inputs::{CreatePermission, UpdatePermission};
use crate::http::jsonapi::{AsResource, Collection, Created, Document};
use crate::services::permission::PermissionFilter;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
    role: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows = state
        .permissions()
        .list(PermissionFilter {
            resource_id: q.resource_id,
            role: q.role,
        })
        .await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = state.permissions().get(id).await?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreatePermission>,
) -> Result<impl IntoResponse, ApiError> {
    let row = state
        .permissions()
        .create(body, actor.map(|Extension(a)| a))
        .await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdatePermission>,
) -> Result<Document, ApiError> {
    let row = state
        .permissions()
        .update(id, body, actor.map(|Extension(a)| a))
        .await?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state
        .permissions()
        .delete(id, actor.map(|Extension(a)| a))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
