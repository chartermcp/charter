//! Update an existing permission.

use uuid::Uuid;

use crate::db::PermissionRow;
use crate::registry::{Permissions, RegistryError};
use kernel::types::UpdatePermissionInput;

/// Validate and patch a permission by id.
pub async fn update_permission(
    permissions: &Permissions,
    id: Uuid,
    input: UpdatePermissionInput,
) -> Result<Option<PermissionRow>, RegistryError> {
    permissions.update(id, input).await
}
