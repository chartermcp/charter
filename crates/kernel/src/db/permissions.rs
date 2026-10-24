use std::sync::Arc;

use crate::types::Patch;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub role: String,
    pub action: String,
    pub fields: Value,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct CreatePermission {
    pub resource_id: Uuid,
    pub role: String,
    pub action: String,
    pub fields: Value,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
}

impl TryFrom<crate::types::CreatePermissionInput> for CreatePermission {
    type Error = serde_json::Error;

    fn try_from(
        input: crate::types::CreatePermissionInput,
    ) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            resource_id: input.resource_id,
            role: input.role,
            action: input.action,
            fields: serde_json::to_value(&input.fields)?,
            filters: input.filters.map(Value::Array),
            checks: input.checks.map(Value::Array),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpdatePermission {
    pub role: Option<String>,
    pub action: Option<String>,
    pub fields: Option<Value>,
    pub filters: Patch<Value>,
    pub checks: Patch<Value>,
}

impl TryFrom<crate::types::UpdatePermissionInput> for UpdatePermission {
    type Error = serde_json::Error;

    fn try_from(
        input: crate::types::UpdatePermissionInput,
    ) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            role: input.role,
            action: input.action,
            fields: input
                .fields
                .as_ref()
                .map(serde_json::to_value)
                .transpose()?,
            filters: input.filters.map(Value::Array),
            checks: input.checks.map(Value::Array),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct PermissionsFilter {
    pub resource_id: Option<Uuid>,
    pub role: Option<String>,
}

/// Encode a jsonb-column value for the [`crate::db::Database`] port: objects and
/// arrays already bind natively as jsonb, so only scalars need the
/// `$n::jsonb` round trip through text. `None` becomes SQL NULL.
fn jsonb_param(value: Option<&Value>) -> Value {
    match value {
        None => Value::Null,
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
        Some(v) => Value::String(v.to_string()),
    }
}

#[derive(Clone)]
pub struct Permissions {
    db: Arc<dyn Database>,
}

#[allow(clippy::same_name_method)] // mirrored by registry ports
impl Permissions {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self, filter: PermissionsFilter) -> Result<Vec<PermissionRow>> {
        let rows = match (filter.resource_id, filter.role.as_deref()) {
            (Some(rid), Some(role)) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM metadata_permissions p \
                         WHERE p.resource_id = $1::uuid AND p.role = $2 ORDER BY p.action",
                        &[json!(rid), json!(role)],
                    )
                    .await?
            }
            (Some(rid), None) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM metadata_permissions p \
                         WHERE p.resource_id = $1::uuid ORDER BY p.role, p.action",
                        &[json!(rid)],
                    )
                    .await?
            }
            (None, Some(role)) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM metadata_permissions p \
                         WHERE p.role = $1 ORDER BY p.resource_id, p.action",
                        &[json!(role)],
                    )
                    .await?
            }
            (None, None) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM metadata_permissions p \
                         ORDER BY p.resource_id, p.role, p.action",
                        &[],
                    )
                    .await?
            }
        };
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<PermissionRow>> {
        let rows = self
            .db
            .query_as::<PermissionRow>(
                "SELECT to_jsonb(p) FROM metadata_permissions p WHERE p.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreatePermission) -> Result<PermissionRow> {
        let rows = self
            .db
            .query_as::<PermissionRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_permissions (resource_id, role, action, fields, filters, checks)
                     VALUES ($1::uuid, $2, $3, $4::jsonb, $5::jsonb, $6::jsonb)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.resource_id),
                    json!(input.role),
                    json!(input.action),
                    jsonb_param(Some(&input.fields)),
                    jsonb_param(input.filters.as_ref()),
                    jsonb_param(input.checks.as_ref()),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdatePermission) -> Result<Option<PermissionRow>> {
        let (filters_set, filters_value) = input.filters.into_sql();
        let (checks_set, checks_value) = input.checks.into_sql();

        let rows = self
            .db
            .query_as::<PermissionRow>(
                "WITH updated AS (
                     UPDATE metadata_permissions SET
                         role       = COALESCE($2, role),
                         action     = COALESCE($3, action),
                         fields     = COALESCE($4::jsonb, fields),
                         filters    = CASE WHEN $5 THEN $6::jsonb ELSE filters END,
                         checks     = CASE WHEN $7 THEN $8::jsonb ELSE checks END,
                         updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(input.role),
                    json!(input.action),
                    jsonb_param(input.fields.as_ref()),
                    json!(filters_set),
                    jsonb_param(filters_value.as_ref()),
                    json!(checks_set),
                    jsonb_param(checks_value.as_ref()),
                ],
            )
            .await?;

        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_permissions WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
