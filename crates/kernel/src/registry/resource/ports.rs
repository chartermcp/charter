//! Persistence ports for the Resource aggregate (row + bindings + permissions).
//!
//! Adapters live under `crate::db`; application services call these traits so
//! domain code does not name concrete SQL façades.

use async_trait::async_trait;
use uuid::Uuid;

use crate::db::{
    AttachField, CreatePermission, CreateResource, PermissionRow, PermissionsFilter, ResourceField,
    ResourceFieldsFilter, ResourceRow, ResourceWithRelations, Result, UpdatePermission,
    UpdateResource, UpdateResourceField,
};
use crate::types::{FieldId, ResourceId};

/// Load and save the resource aggregate root (and its primary read model).
#[async_trait]
pub trait ResourceRepository: Send + Sync {
    async fn list(&self) -> Result<Vec<ResourceRow>>;
    async fn get(&self, id: ResourceId) -> Result<Option<ResourceRow>>;
    async fn find(&self, id_or_name: &str) -> Result<Option<ResourceWithRelations>>;
    async fn exists_by_name(&self, name: &str) -> Result<bool>;
    async fn create(&self, input: CreateResource) -> Result<ResourceRow>;
    async fn update(&self, id: ResourceId, input: UpdateResource) -> Result<Option<ResourceRow>>;
    async fn delete(&self, id: ResourceId) -> Result<bool>;
}

/// Per-resource field bindings (children of the resource aggregate).
#[async_trait]
pub trait BindingRepository: Send + Sync {
    async fn list(&self, filter: ResourceFieldsFilter) -> Result<Vec<ResourceField>>;
    async fn get(
        &self,
        resource_id: ResourceId,
        field_id: FieldId,
    ) -> Result<Option<ResourceField>>;
    async fn attach(&self, input: AttachField) -> Result<ResourceField>;
    async fn update(
        &self,
        resource_id: ResourceId,
        field_id: FieldId,
        input: UpdateResourceField,
    ) -> Result<Option<ResourceField>>;
    async fn detach(&self, resource_id: ResourceId, field_id: FieldId) -> Result<bool>;
}

/// Permissions scoped to a resource (children of the resource aggregate).
#[async_trait]
pub trait PermissionRepository: Send + Sync {
    async fn list(&self, filter: PermissionsFilter) -> Result<Vec<PermissionRow>>;
    async fn get(&self, id: Uuid) -> Result<Option<PermissionRow>>;
    async fn create(&self, input: CreatePermission) -> Result<PermissionRow>;
    async fn update(&self, id: Uuid, input: UpdatePermission) -> Result<Option<PermissionRow>>;
    async fn delete(&self, id: Uuid) -> Result<bool>;
}

// Façade methods keep their names; the port mirrors them for domain callers.
#[allow(clippy::same_name_method)]
#[async_trait]
impl ResourceRepository for crate::db::Resources {
    async fn list(&self) -> Result<Vec<ResourceRow>> {
        self.list().await
    }

    async fn get(&self, id: ResourceId) -> Result<Option<ResourceRow>> {
        self.get(id.as_uuid()).await
    }

    async fn find(&self, id_or_name: &str) -> Result<Option<ResourceWithRelations>> {
        self.find(id_or_name).await
    }

    async fn exists_by_name(&self, name: &str) -> Result<bool> {
        self.exists_by_name(name).await
    }

    async fn create(&self, input: CreateResource) -> Result<ResourceRow> {
        self.create(input).await
    }

    async fn update(&self, id: ResourceId, input: UpdateResource) -> Result<Option<ResourceRow>> {
        self.update(id.as_uuid(), input).await
    }

    async fn delete(&self, id: ResourceId) -> Result<bool> {
        self.delete(id.as_uuid()).await
    }
}

#[allow(clippy::same_name_method)]
#[async_trait]
impl BindingRepository for crate::db::ResourceFields {
    async fn list(&self, filter: ResourceFieldsFilter) -> Result<Vec<ResourceField>> {
        self.list(filter).await
    }

    async fn get(
        &self,
        resource_id: ResourceId,
        field_id: FieldId,
    ) -> Result<Option<ResourceField>> {
        self.get(resource_id.as_uuid(), field_id.as_uuid()).await
    }

    async fn attach(&self, input: AttachField) -> Result<ResourceField> {
        self.attach(input).await
    }

    async fn update(
        &self,
        resource_id: ResourceId,
        field_id: FieldId,
        input: UpdateResourceField,
    ) -> Result<Option<ResourceField>> {
        self.update(resource_id.as_uuid(), field_id.as_uuid(), input)
            .await
    }

    async fn detach(&self, resource_id: ResourceId, field_id: FieldId) -> Result<bool> {
        self.detach(resource_id.as_uuid(), field_id.as_uuid()).await
    }
}

#[allow(clippy::same_name_method)]
#[async_trait]
impl PermissionRepository for crate::db::Permissions {
    async fn list(&self, filter: PermissionsFilter) -> Result<Vec<PermissionRow>> {
        self.list(filter).await
    }

    async fn get(&self, id: Uuid) -> Result<Option<PermissionRow>> {
        self.get(id).await
    }

    async fn create(&self, input: CreatePermission) -> Result<PermissionRow> {
        self.create(input).await
    }

    async fn update(&self, id: Uuid, input: UpdatePermission) -> Result<Option<PermissionRow>> {
        self.update(id, input).await
    }

    async fn delete(&self, id: Uuid) -> Result<bool> {
        self.delete(id).await
    }
}
