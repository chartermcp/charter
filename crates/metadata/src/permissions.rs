use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{
    CreatePermission as DbCreate, PermissionRow, Permissions, PermissionsFilter,
    UpdatePermission as DbUpdate,
};
use ledger::Actor;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::Valid;

use crate::AppState;
use crate::audit;
use crate::error::ApiError;
use crate::inputs::{CreatePermission, UpdatePermission};
use crate::jsonapi::{AsResource, Collection, Created, Document, Resource, one_relationship};
use crate::resources::TYPE_NAME as RESOURCE_TYPE;

pub(crate) const TYPE_NAME: &str = "permissions";

impl AsResource for PermissionRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "role": self.role,
                "action": self.action,
                "fields": self.fields,
                "filters": self.filters,
                "checks": self.checks,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: Some(one_relationship(
                "resource",
                RESOURCE_TYPE,
                self.resource_id,
            )),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
    role: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, ApiError> {
    let rows = Permissions::new(Arc::clone(&state.db))
        .list(PermissionsFilter {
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
    let row = Permissions::new(Arc::clone(&state.db)).get(id).await?;
    row.map(|r| Document {
        data: r.as_resource(),
    })
    .ok_or(ApiError::NotFound)
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    Valid(body): Valid<CreatePermission>,
) -> Result<impl IntoResponse, ApiError> {
    let fields = serde_json::to_value(&body.fields)?;
    let filters = body.filters.as_ref().map(|v| Value::Array(v.clone()));
    let checks = body.checks.as_ref().map(|v| Value::Array(v.clone()));

    let row = Permissions::new(Arc::clone(&state.db))
        .create(DbCreate {
            resource_id: body.resource_id,
            role: body.role,
            action: body.action,
            fields,
            filters,
            checks,
        })
        .await?;
    audit::record(
        &state.pool,
        actor.map(|Extension(a)| a),
        "permission.created",
        audit::object("permission", row.id),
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
    Valid(body): Valid<UpdatePermission>,
) -> Result<Document, ApiError> {
    let fields_value = match body.fields.as_ref() {
        Some(f) => Some(serde_json::to_value(f)?),
        None => None,
    };
    let filters = body.filters.map(|opt| opt.map(Value::Array));
    let checks = body.checks.map(|opt| opt.map(Value::Array));

    let row = Permissions::new(Arc::clone(&state.db))
        .update(
            id,
            DbUpdate {
                role: body.role,
                action: body.action,
                fields: fields_value,
                filters,
                checks,
            },
        )
        .await?
        .ok_or(ApiError::NotFound)?;
    audit::record(
        &state.pool,
        actor.map(|Extension(a)| a),
        "permission.updated",
        audit::object("permission", row.id),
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
    if Permissions::new(Arc::clone(&state.db)).delete(id).await? {
        audit::record(
            &state.pool,
            actor.map(|Extension(a)| a),
            "permission.deleted",
            audit::object("permission", id),
            None,
        )
        .await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
