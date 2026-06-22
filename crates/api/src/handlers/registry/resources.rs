//! `/v1/metadata/resources` CRUD. Thin adapters over
//! [`RegistryResourceService`](crate::services::registry_resource::RegistryResourceService):
//! extract the request, call the service, and format the JSON:API response.

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use ledger::Actor;
use uuid::Uuid;
use validation::Valid;

use crate::error::ApiError;
use crate::http::inputs::{CreateResource, UpdateResource};
use crate::http::jsonapi::{AsResource, Collection, Created, Document};
use crate::state::AppState;

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows = state.resources().list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = state.resources().get(id).await?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateResource>,
) -> Result<impl IntoResponse, ApiError> {
    let row = state
        .resources()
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
    Valid(body): Valid<UpdateResource>,
) -> Result<Document, ApiError> {
    let row = state
        .resources()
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
        .resources()
        .delete(id, actor.map(|Extension(a)| a))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
