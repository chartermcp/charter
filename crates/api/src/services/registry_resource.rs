//! `RegistryResourceService` — CRUD over the `resources` registry table,
//! composing the `db::Resources` repository + the `Ledger` for audit.
//!
//! Ported from `metadata/src/resources.rs`: the repository calls,
//! `DbCreate`/`DbUpdate` construction, and `audit::record` writes live here;
//! the handlers stay thin and only format the JSON:API response.

use std::sync::Arc;

use db::{
    CreateResource as DbCreate, Database, ResourceRow, Resources, UpdateResource as DbUpdate,
};
use ledger::{Actor, Ledger};
use serde_json::json;
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::inputs::{CreateResource, UpdateResource};
use crate::http::jsonapi::{AsResource, Resource};
use crate::services::audit;

/// JSON:API `type` for resource objects.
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

#[derive(Clone)]
pub(crate) struct RegistryResourceService {
    pub(crate) db: Arc<dyn Database>,
    pub(crate) ledger: Arc<dyn Ledger>,
}

impl RegistryResourceService {
    pub(crate) fn new(db: Arc<dyn Database>, ledger: Arc<dyn Ledger>) -> Self {
        Self { db, ledger }
    }

    fn repo(&self) -> Resources {
        Resources::new(Arc::clone(&self.db))
    }

    /// List every registry resource.
    pub(crate) async fn list(&self) -> Result<Vec<ResourceRow>, ApiError> {
        Ok(self.repo().list().await?)
    }

    /// Fetch a single resource by id, or `NotFound`.
    pub(crate) async fn get(&self, id: Uuid) -> Result<ResourceRow, ApiError> {
        self.repo().get(id).await?.ok_or(ApiError::NotFound)
    }

    /// Create a resource, then record a `resource.created` audit entry.
    pub(crate) async fn create(
        &self,
        body: CreateResource,
        actor: Option<Actor>,
    ) -> Result<ResourceRow, ApiError> {
        let row = self
            .repo()
            .create(DbCreate {
                name: body.name,
                description: body.description,
                enabled: body.enabled,
                read_only: body.read_only,
                allow_anonymous_access: body.allow_anonymous_access,
            })
            .await?;
        audit::record(
            &self.ledger,
            actor,
            "resource.created",
            audit::object("resource", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Apply a partial update, then record a `resource.updated` audit entry.
    /// Returns `NotFound` when the row does not exist.
    pub(crate) async fn update(
        &self,
        id: Uuid,
        body: UpdateResource,
        actor: Option<Actor>,
    ) -> Result<ResourceRow, ApiError> {
        let row = self
            .repo()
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
            &self.ledger,
            actor,
            "resource.updated",
            audit::object("resource", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Delete a resource, recording a `resource.deleted` audit entry. Returns
    /// `NotFound` when no row was removed.
    pub(crate) async fn delete(&self, id: Uuid, actor: Option<Actor>) -> Result<(), ApiError> {
        if self.repo().delete(id).await? {
            audit::record(
                &self.ledger,
                actor,
                "resource.deleted",
                audit::object("resource", id),
                None,
            )
            .await;
            Ok(())
        } else {
            Err(ApiError::NotFound)
        }
    }
}
