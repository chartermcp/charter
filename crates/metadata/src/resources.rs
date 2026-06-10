use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateResource as DbCreate, ResourceRow, Resources, UpdateResource as DbUpdate};
use ledger::Actor;
use serde_json::json;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::audit;
use crate::error::ApiError;
use crate::inputs::{CreateResource, UpdateResource};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource};

pub(crate) const TYPE_NAME: &str = "resources";

impl AsResource for ResourceRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "name": self.name,
                "description": self.description,
                "enabled": self.enabled,
                "read_only": self.read_only,
                "allow_anonymous_access": self.allow_anonymous_access,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows = Resources::new(Arc::clone(&state.db)).list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = Resources::new(Arc::clone(&state.db)).get(id).await?;
    row.map(|r| Document {
        data: r.as_resource(),
    })
    .ok_or(ApiError::NotFound)
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreateResource>,
) -> Result<impl IntoResponse, ApiError> {
    let row = Resources::new(Arc::clone(&state.db))
        .create(DbCreate {
            name: body.name,
            description: body.description,
            enabled: body.enabled,
            read_only: body.read_only,
            allow_anonymous_access: body.allow_anonymous_access,
        })
        .await?;
    audit::record(
        &state.pool,
        actor.map(|Extension(a)| a),
        "resource.created",
        audit::object("resource", row.id),
        serde_json::to_value(&row).ok(),
    )
    .await;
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
    let row = Resources::new(Arc::clone(&state.db))
        .update(
            id,
            DbUpdate {
                description: body.description,
                enabled: body.enabled,
                read_only: body.read_only,
                allow_anonymous_access: body.allow_anonymous_access,
            },
        )
        .await?
        .ok_or(ApiError::NotFound)?;
    audit::record(
        &state.pool,
        actor.map(|Extension(a)| a),
        "resource.updated",
        audit::object("resource", row.id),
        serde_json::to_value(&row).ok(),
    )
    .await;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if Resources::new(Arc::clone(&state.db)).delete(id).await? {
        audit::record(
            &state.pool,
            actor.map(|Extension(a)| a),
            "resource.deleted",
            audit::object("resource", id),
            None,
        )
        .await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
