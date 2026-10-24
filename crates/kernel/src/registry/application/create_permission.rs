//! Create a permission on a resource.

use crate::db::PermissionRow;
use crate::registry::{Permissions, RegistryError};
use crate::types::CreatePermissionInput;

/// Validate and insert a permission.
pub async fn create_permission(
    permissions: &Permissions,
    input: CreatePermissionInput,
) -> Result<PermissionRow, RegistryError> {
    permissions.create(input).await
}
