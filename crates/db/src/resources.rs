use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;

use crate::{
    Database, FieldRow, Fields, FieldsFilter, PermissionRow, Permissions, PermissionsFilter, Result,
};

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ResourceRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateResource {
    pub name: String,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

/// Outer `Some` means the caller is updating that field; inner `Option` carries
/// the new value (with `None` meaning "set to NULL").
///
/// Bare `Option<bool>` is used for plain scalar updates where there's no
/// meaningful NULL state.
#[allow(clippy::option_option)] // documented 3-state update encoding (see struct doc)
#[derive(Debug, Clone, Default)]
pub struct UpdateResource {
    pub description: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

const COLUMNS: &str = "id, name, description, enabled, read_only, \
     allow_anonymous_access, created_at, updated_at";

/// A resource together with its fields and permissions, returned by
/// `Resources::find`.
///
/// Authorization-aware projection (which fields/permissions a particular
/// caller may see) is done by the callers — this struct is the raw,
/// unfiltered view.
#[derive(Debug, Clone)]
pub struct ResourceWithRelations {
    pub resource: ResourceRow,
    pub fields: Vec<FieldRow>,
    pub permissions: Vec<PermissionRow>,
}

#[derive(Clone)]
pub struct Resources {
    db: Arc<dyn Database>,
}

impl Resources {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self) -> Result<Vec<ResourceRow>> {
        let sql = format!("SELECT {COLUMNS} FROM resources ORDER BY name");
        let rows = sqlx::query_as::<_, ResourceRow>(AssertSqlSafe(sql))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    pub async fn exists_by_name(&self, name: &str) -> Result<bool> {
        let (exists,): (bool,) =
            sqlx::query_as("SELECT EXISTS (SELECT 1 FROM resources WHERE name = $1)")
                .bind(name)
                .fetch_one(&self.pool)
                .await?;
        Ok(exists)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ResourceRow>> {
        let sql = format!("SELECT {COLUMNS} FROM resources WHERE id = $1");
        let row = sqlx::query_as::<_, ResourceRow>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    /// Look up a resource by UUID or by name, then load its fields and
    /// permissions. `id_or_name` is treated as a UUID when it parses as one;
    /// otherwise it's matched against `resources.name`. Returns `None` if no
    /// resource matches.
    pub async fn find(&self, id_or_name: &str) -> Result<Option<ResourceWithRelations>> {
        let resource = if let Ok(id) = Uuid::parse_str(id_or_name) {
            self.get(id).await?
        } else {
            let sql = format!("SELECT {COLUMNS} FROM resources WHERE name = $1");
            sqlx::query_as::<_, ResourceRow>(AssertSqlSafe(sql))
                .bind(id_or_name)
                .fetch_optional(&self.pool)
                .await?
        };

        let Some(resource) = resource else {
            return Ok(None);
        };

        let fields = Fields::new(self.pool.clone())
            .list(FieldsFilter {
                resource_id: Some(resource.id),
            })
            .await?;
        let permissions = Permissions::new(self.pool.clone())
            .list(PermissionsFilter {
                resource_id: Some(resource.id),
                role: None,
            })
            .await?;

        Ok(Some(ResourceWithRelations {
            resource,
            fields,
            permissions,
        }))
    }

    pub async fn create(&self, input: CreateResource) -> Result<ResourceRow> {
        let sql = format!(
            "INSERT INTO resources
                (name, description, enabled, read_only, allow_anonymous_access)
             VALUES ($1, $2, COALESCE($3, true), COALESCE($4, false), COALESCE($5, false))
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, ResourceRow>(AssertSqlSafe(sql))
            .bind(&input.name)
            .bind(&input.description)
            .bind(input.enabled)
            .bind(input.read_only)
            .bind(input.allow_anonymous_access)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdateResource) -> Result<Option<ResourceRow>> {
        let description_set = input.description.is_some();
        let description_value = input.description.unwrap_or(None);

        let sql = format!(
            "UPDATE resources SET
                description            = CASE WHEN $2 THEN $3 ELSE description END,
                enabled                = COALESCE($4, enabled),
                read_only              = COALESCE($5, read_only),
                allow_anonymous_access = COALESCE($6, allow_anonymous_access),
                updated_at             = now()
             WHERE id = $1
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, ResourceRow>(AssertSqlSafe(sql))
            .bind(id)
            .bind(description_set)
            .bind(description_value)
            .bind(input.enabled)
            .bind(input.read_only)
            .bind(input.allow_anonymous_access)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM resources WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
