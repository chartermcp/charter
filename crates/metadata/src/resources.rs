use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{CreateResource as DbCreate, ResourceRow, Resources, UpdateResource as DbUpdate};
use serde_json::json;
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::error::ApiError;
use crate::inputs::{CreateResource, UpdateResource};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource};

pub const TYPE_NAME: &str = "resources";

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
                "enable_soft_delete": self.enable_soft_delete,
                "allow_anonymous_access": self.allow_anonymous_access,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

pub async fn list(State(state): State<AppState>) -> Result<Collection, ApiError> {
    let rows = Resources::new(state.pool.clone()).list().await?;
    Ok(Collection {
        data: rows.iter().map(AsResource::as_resource).collect(),
    })
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Document, ApiError> {
    let row = Resources::new(state.pool.clone()).get(id).await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreateResource>,
) -> Result<impl IntoResponse, ApiError> {
    let row = Resources::new(state.pool.clone())
        .create(DbCreate {
            name: body.name,
            description: body.description,
            enabled: body.enabled,
            read_only: body.read_only,
            enable_soft_delete: body.enable_soft_delete,
            allow_anonymous_access: body.allow_anonymous_access,
        })
        .await?;
    Ok(Created(Document { data: row.as_resource() }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdateResource>,
) -> Result<Document, ApiError> {
    let row = Resources::new(state.pool.clone())
        .update(
            id,
            DbUpdate {
                description: body.description,
                enabled: body.enabled,
                read_only: body.read_only,
                enable_soft_delete: body.enable_soft_delete,
                allow_anonymous_access: body.allow_anonymous_access,
            },
        )
        .await?;
    row.map(|r| Document { data: r.as_resource() })
        .ok_or(ApiError::NotFound)
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if Resources::new(state.pool.clone()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
