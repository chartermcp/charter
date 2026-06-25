//! `/v1/metadata/fields` CRUD. Thin adapters over
//! [`FieldService`](crate::services::field::FieldService): extract the request,
//! call the service, and format the JSON:API response.

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::FieldsFilter;
use ledger::Actor;
use serde::Deserialize;
use uuid::Uuid;
use validation::Valid;

use crate::error::ApiError;
use crate::http::inputs::{CreateFieldInput, UpdateFieldInput};
use crate::http::jsonapi::{AsResource, Collection, Created, Document};
use crate::state::AppState;

/// Query string for the list endpoint: `?resource_id=` scopes to one resource.
#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows = state
        .fields()
        .list(FieldsFilter {
            resource_id: q.resource_id,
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
    let row = state.fields().get(id).await?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateFieldInput>,
) -> Result<impl IntoResponse, ApiError> {
    let row = state
        .fields()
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
    Valid(body): Valid<UpdateFieldInput>,
) -> Result<Document, ApiError> {
    let row = state
        .fields()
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
        .fields()
        .delete(id, actor.map(|Extension(a)| a))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
