use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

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

#[allow(clippy::option_option)] // outer Some = "update this column"; inner Option = SQL NULL
#[derive(Debug, Clone, Default)]
pub struct UpdatePermission {
    pub role: Option<String>,
    pub action: Option<String>,
    pub fields: Option<Value>,
    pub filters: Option<Option<Value>>,
    pub checks: Option<Option<Value>>,
}

#[derive(Debug, Clone, Default)]
pub struct PermissionsFilter {
    pub resource_id: Option<Uuid>,
    pub role: Option<String>,
}

/// Encode a jsonb-column value for the [`crate::Database`] port: serialize to
/// text so it binds as a string and re-parses with an explicit `$n::jsonb` cast
/// (the port binds bare scalars as native types, which a `jsonb` column rejects).
/// `None` becomes a SQL NULL.
fn jsonb_param(value: Option<&Value>) -> Value {
    value.map_or(Value::Null, |v| Value::String(v.to_string()))
}

#[derive(Clone)]
pub struct Permissions {
    db: Arc<dyn Database>,
}

impl Permissions {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self, filter: PermissionsFilter) -> Result<Vec<PermissionRow>> {
        let rows = match (filter.resource_id, filter.role.as_deref()) {
            (Some(rid), Some(role)) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM permissions p \
                         WHERE p.resource_id = $1::uuid AND p.role = $2 ORDER BY p.action",
                        &[json!(rid), json!(role)],
                    )
                    .await?
            }
            (Some(rid), None) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM permissions p \
                         WHERE p.resource_id = $1::uuid ORDER BY p.role, p.action",
                        &[json!(rid)],
                    )
                    .await?
            }
            (None, Some(role)) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM permissions p \
                         WHERE p.role = $1 ORDER BY p.resource_id, p.action",
                        &[json!(role)],
                    )
                    .await?
            }
            (None, None) => {
                self.db
                    .query_as::<PermissionRow>(
                        "SELECT to_jsonb(p) FROM permissions p \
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
                "SELECT to_jsonb(p) FROM permissions p WHERE p.id = $1::uuid",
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
                     INSERT INTO permissions (resource_id, role, action, fields, filters, checks)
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
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdatePermission) -> Result<Option<PermissionRow>> {
        let filters_set = input.filters.is_some();
        let filters_value = input.filters.unwrap_or(None);
        let checks_set = input.checks.is_some();
        let checks_value = input.checks.unwrap_or(None);

        let rows = self
            .db
            .query_as::<PermissionRow>(
                "WITH updated AS (
                     UPDATE permissions SET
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
                "DELETE FROM permissions WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
