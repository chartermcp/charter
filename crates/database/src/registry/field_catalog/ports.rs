//! Persistence port for the shared field definition catalog.
//!
//! Field definitions are reusable across resources and are not children of a
//! single resource aggregate.

use async_trait::async_trait;
use uuid::Uuid;

use crate::db::{CreateField, FieldRow, Result, UpdateField};
use kernel::types::FieldId;

/// Shared field-definition catalog (not owned by one resource).
#[async_trait]
pub trait FieldCatalog: Send + Sync {
    async fn list(&self) -> Result<Vec<FieldRow>>;
    async fn get(&self, id: FieldId) -> Result<Option<FieldRow>>;
    async fn get_by_name(&self, name: &str) -> Result<Option<FieldRow>>;
    async fn binding_count(&self, id: FieldId) -> Result<u64>;
    async fn create(&self, input: CreateField) -> Result<FieldRow>;
    async fn update(&self, id: FieldId, input: UpdateField) -> Result<Option<FieldRow>>;
    async fn delete(&self, id: FieldId) -> Result<bool>;
    async fn targeting_resource(&self, resource_name: &str) -> Result<Vec<FieldRow>>;
}

#[allow(clippy::same_name_method)]
#[async_trait]
impl FieldCatalog for crate::db::Fields {
    async fn list(&self) -> Result<Vec<FieldRow>> {
        self.list().await
    }

    async fn get(&self, id: FieldId) -> Result<Option<FieldRow>> {
        self.get(id.as_uuid()).await
    }

    async fn get_by_name(&self, name: &str) -> Result<Option<FieldRow>> {
        self.get_by_name(name).await
    }

    async fn binding_count(&self, id: FieldId) -> Result<u64> {
        self.binding_count(id.as_uuid()).await
    }

    async fn create(&self, input: CreateField) -> Result<FieldRow> {
        self.create(input).await
    }

    async fn update(&self, id: FieldId, input: UpdateField) -> Result<Option<FieldRow>> {
        self.update(id.as_uuid(), input).await
    }

    async fn delete(&self, id: FieldId) -> Result<bool> {
        self.delete(id.as_uuid()).await
    }

    async fn targeting_resource(&self, resource_name: &str) -> Result<Vec<FieldRow>> {
        self.targeting_resource(resource_name).await
    }
}

/// Convenience: parse a path segment as [`FieldId`] when it is a UUID.
#[must_use]
pub fn field_id_from_str(raw: &str) -> Option<FieldId> {
    Uuid::parse_str(raw).ok().map(FieldId::new)
}
