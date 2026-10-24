//! Create a field definition in the shared catalog.

use crate::db::FieldRow;
use crate::registry::{Fields, RegistryError};
use crate::types::CreateFieldInput;

/// Validate and insert a field definition.
pub async fn create_field(
    fields: &Fields,
    input: CreateFieldInput,
) -> Result<FieldRow, RegistryError> {
    fields.create(input).await
}
