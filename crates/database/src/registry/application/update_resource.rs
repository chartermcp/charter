//! Update a registry resource.

use uuid::Uuid;

use crate::db::ResourceRow;
use crate::registry::{RegistryError, Resources};
use kernel::types::UpdateResourceInput;

/// Validate and patch a resource by id.
pub async fn update_resource(
    resources: &Resources,
    id: Uuid,
    input: UpdateResourceInput,
) -> Result<Option<ResourceRow>, RegistryError> {
    resources.update(id, input).await
}
