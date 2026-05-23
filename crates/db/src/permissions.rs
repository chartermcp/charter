use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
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

const COLUMNS: &str =
    "id, resource_id, role, action, fields, filters, checks, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct Permissions {
    pool: PgPool,
}

impl Permissions {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn list(&self, filter: PermissionsFilter) -> Result<Vec<PermissionRow>> {
        let rows = match (filter.resource_id, filter.role.as_deref()) {
            (Some(rid), Some(role)) => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM sn_permissions \
                     WHERE resource_id = $1 AND role = $2 \
                     ORDER BY action"
                );
                sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
                    .bind(rid)
                    .bind(role)
                    .fetch_all(&self.pool)
                    .await?
            }
            (Some(rid), None) => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM sn_permissions \
                     WHERE resource_id = $1 ORDER BY role, action"
                );
                sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
                    .bind(rid)
                    .fetch_all(&self.pool)
                    .await?
            }
            (None, Some(role)) => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM sn_permissions \
                     WHERE role = $1 ORDER BY resource_id, action"
                );
                sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
                    .bind(role)
                    .fetch_all(&self.pool)
                    .await?
            }
            (None, None) => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM sn_permissions ORDER BY resource_id, role, action"
                );
                sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<PermissionRow>> {
        let sql = format!("SELECT {COLUMNS} FROM sn_permissions WHERE id = $1");
        let row = sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreatePermission) -> Result<PermissionRow> {
        let sql = format!(
            "INSERT INTO sn_permissions (resource_id, role, action, fields, filters, checks)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
            .bind(input.resource_id)
            .bind(&input.role)
            .bind(&input.action)
            .bind(&input.fields)
            .bind(&input.filters)
            .bind(&input.checks)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdatePermission) -> Result<Option<PermissionRow>> {
        let filters_set = input.filters.is_some();
        let filters_value = input.filters.unwrap_or(None);
        let checks_set = input.checks.is_some();
        let checks_value = input.checks.unwrap_or(None);

        let sql = format!(
            "UPDATE sn_permissions SET
                role       = COALESCE($2, role),
                action     = COALESCE($3, action),
                fields     = COALESCE($4, fields),
                filters    = CASE WHEN $5 THEN $6 ELSE filters END,
                checks     = CASE WHEN $7 THEN $8 ELSE checks END,
                updated_at = now()
             WHERE id = $1
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, PermissionRow>(AssertSqlSafe(sql))
            .bind(id)
            .bind(&input.role)
            .bind(&input.action)
            .bind(&input.fields)
            .bind(filters_set)
            .bind(&filters_value)
            .bind(checks_set)
            .bind(&checks_value)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM sn_permissions WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
