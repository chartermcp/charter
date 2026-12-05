//! Create a registry resource.

use crate::db::ResourceRow;
use crate::registry::{RegistryError, Resources};
use kernel::types::CreateResourceInput;

/// Validate and insert a resource.
pub async fn create_resource(resources: &Resources, input: CreateResourceInput) -> Result<ResourceRow, RegistryError> {
    resources.create(input).await
}
