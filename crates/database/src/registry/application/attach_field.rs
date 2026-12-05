//! Attach a catalog field to a resource.

use crate::db::ResourceField;
use crate::registry::{RegistryError, ResourceFields};
use kernel::types::AttachFieldInput;

/// Validate and bind a field onto a resource (id or name).
pub async fn attach_field(
    bindings: &ResourceFields,
    resource: &str,
    input: AttachFieldInput,
) -> Result<ResourceField, RegistryError> {
    bindings.attach(resource, input).await
}
