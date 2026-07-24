//! `/v1/metadata/permissions` CRUD, straight over the [`db::Permissions`]
//! repository.
//!
//! Like `fields`, a permission is a child of a resource and carries a
//! `resource` relationship. The `fields`/`filters`/`checks` jsonb translation
//! that used to live in `PermissionService` is inlined here.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::{
    CreatePermission as DbCreate, PermissionRow, Permissions, PermissionsFilter,
    UpdatePermission as DbUpdate,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::Valid;

use crate::handlers::metadata::error::MetadataError;
use crate::handlers::metadata::inputs::{CreatePermission, UpdatePermission};
use crate::handlers::metadata::jsonapi::{
    AsResource, Collection, Created, Document, Resource, one_relationship,
};
use crate::handlers::metadata::resources::TYPE_NAME as RESOURCE_TYPE;
use crate::state::AppState;

/// JSON:API `type` for permission objects.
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

/// Query string for the list endpoint: `?resource_id=&role=`.
#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    resource_id: Option<Uuid>,
    role: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Collection, MetadataError> {
    let rows = Permissions::new(state.db())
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
) -> Result<Document, MetadataError> {
    let row = Permissions::new(state.db())
        .get(id)
        .await?
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Valid(body): Valid<CreatePermission>,
) -> Result<impl IntoResponse, MetadataError> {
    let fields = serde_json::to_value(&body.fields)?;
    let filters = body.filters.as_ref().map(|v| Value::Array(v.clone()));
    let checks = body.checks.as_ref().map(|v| Value::Array(v.clone()));

    let row = Permissions::new(state.db())
        .create(DbCreate {
            resource_id: body.resource_id,
            role: body.role,
            action: body.action,
            fields,
            filters,
            checks,
        })
        .await?;
    Ok(Created(Document {
        data: row.as_resource(),
    }))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Valid(body): Valid<UpdatePermission>,
) -> Result<Document, MetadataError> {
    let fields_value = match body.fields.as_ref() {
        Some(f) => Some(serde_json::to_value(f)?),
        None => None,
    };
    let filters = body.filters.map(|opt| opt.map(Value::Array));
    let checks = body.checks.map(|opt| opt.map(Value::Array));

    let row = Permissions::new(state.db())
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
        .ok_or(MetadataError::NotFound)?;
    Ok(Document {
        data: row.as_resource(),
    })
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, MetadataError> {
    if Permissions::new(state.db()).delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(MetadataError::NotFound)
    }
}
