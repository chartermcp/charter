//! `/v1/metadata/webhooks` CRUD. Thin adapters over
//! [`WebhookService`](crate::services::webhook::WebhookService): extract the
//! request, call the service, and format the JSON:API response.

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use ledger::Actor;
use uuid::Uuid;
use validation::Valid;

use crate::error::ApiError;
use crate::http::inputs::{CreateWebhookInput, UpdateWebhookInput};
use crate::http::jsonapi::{AsResource, Collection, Created, Document};
use crate::state::AppState;

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows = state.webhooks().list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = state.webhooks().get(id).await?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateWebhookInput>,
) -> Result<impl IntoResponse, ApiError> {
    let row = state
        .webhooks()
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
    Valid(body): Valid<UpdateWebhookInput>,
) -> Result<Document, ApiError> {
    let row = state
        .webhooks()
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
        .webhooks()
        .delete(id, actor.map(|Extension(a)| a))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
