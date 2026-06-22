//! `PermissionService` — CRUD over the `permissions` registry table, composing
//! the `db::Permissions` repository + the `Ledger` for audit.
//!
//! Ported from `metadata/src/permissions.rs`: the repository calls, the
//! `fields`/`filters`/`checks` JSON conversion, `DbCreate`/`DbUpdate`
//! construction, and `audit::record` writes live here; the handlers stay thin.

use std::sync::Arc;

use db::{
    CreatePermission as DbCreate, Database, PermissionRow, Permissions, PermissionsFilter,
    UpdatePermission as DbUpdate,
};
use ledger::{Actor, Ledger};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::inputs::{CreatePermission, UpdatePermission};
use crate::http::jsonapi::{AsResource, Resource, one_relationship};
use crate::services::audit;
use crate::services::registry_resource::TYPE_NAME as RESOURCE_TYPE;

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

/// Parsed `?resource_id=&role=` list filter, translated into a
/// [`PermissionsFilter`] by [`PermissionService::list`]. `Default` (both fields
/// `None`) means "no filter — list everything", as used by the openapi handler.
#[derive(Default)]
pub(crate) struct PermissionFilter {
    pub resource_id: Option<Uuid>,
    pub role: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PermissionService {
    pub(crate) permissions: Permissions,
    pub(crate) ledger: Arc<dyn Ledger>,
}

impl PermissionService {
    pub(crate) fn new(db: Arc<dyn Database>, ledger: Arc<dyn Ledger>) -> Self {
        Self {
            permissions: Permissions::new(db),
            ledger,
        }
    }

    /// List permissions, optionally filtered by resource and/or role.
    pub(crate) async fn list(
        &self,
        filter: PermissionFilter,
    ) -> Result<Vec<PermissionRow>, ApiError> {
        Ok(self
            .permissions
            .list(PermissionsFilter {
                resource_id: filter.resource_id,
                role: filter.role,
            })
            .await?)
    }

    /// Fetch a single permission by id, or `NotFound`.
    pub(crate) async fn get(&self, id: Uuid) -> Result<PermissionRow, ApiError> {
        self.permissions.get(id).await?.ok_or(ApiError::NotFound)
    }

    /// Create a permission, then record a `permission.created` audit entry.
    pub(crate) async fn create(
        &self,
        body: CreatePermission,
        actor: Option<Actor>,
    ) -> Result<PermissionRow, ApiError> {
        let fields = serde_json::to_value(&body.fields)?;
        let filters = body.filters.as_ref().map(|v| Value::Array(v.clone()));
        let checks = body.checks.as_ref().map(|v| Value::Array(v.clone()));

        let row = self
            .permissions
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
            &self.ledger,
            actor,
            "permission.created",
            audit::object("permission", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Apply a partial update, then record a `permission.updated` audit entry.
    /// Returns `NotFound` when the row does not exist.
    pub(crate) async fn update(
        &self,
        id: Uuid,
        body: UpdatePermission,
        actor: Option<Actor>,
    ) -> Result<PermissionRow, ApiError> {
        let fields_value = match body.fields.as_ref() {
            Some(f) => Some(serde_json::to_value(f)?),
            None => None,
        };
        let filters = body.filters.map(|opt| opt.map(Value::Array));
        let checks = body.checks.map(|opt| opt.map(Value::Array));

        let row = self
            .permissions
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
            &self.ledger,
            actor,
            "permission.updated",
            audit::object("permission", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Delete a permission, recording a `permission.deleted` audit entry.
    /// Returns `NotFound` when no row was removed.
    pub(crate) async fn delete(&self, id: Uuid, actor: Option<Actor>) -> Result<(), ApiError> {
        if self.permissions.delete(id).await? {
            audit::record(
                &self.ledger,
                actor,
                "permission.deleted",
                audit::object("permission", id),
                None,
            )
            .await;
            Ok(())
        } else {
            Err(ApiError::NotFound)
        }
    }
}
