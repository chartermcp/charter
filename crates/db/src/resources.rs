use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use types::Patch;
use uuid::Uuid;

use crate::resource_fields::RESOURCE_FIELD_SELECT;
use crate::{
    Database, DatabaseError, DatabaseExt, PermissionRow, ResourceField, Result, safe_table_name,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default)]
pub struct UpdateResource {
    pub description: Patch<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

/// A resource together with its fields and permissions, returned by
/// `Resources::find`. The raw, unfiltered view — authorization-aware
/// projection is done by callers.
#[derive(Debug, Clone)]
pub struct ResourceWithRelations {
    pub resource: ResourceRow,
    pub fields: Vec<ResourceField>,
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
        let rows = self
            .db
            .query_as::<ResourceRow>(
                "SELECT to_jsonb(r) FROM metadata_resources r ORDER BY r.name",
                &[],
            )
            .await?;
        Ok(rows)
    }

    pub async fn exists_by_name(&self, name: &str) -> Result<bool> {
        let rows = self
            .db
            .query_as::<bool>(
                "SELECT to_jsonb(EXISTS (SELECT 1 FROM metadata_resources WHERE name = $1))",
                &[json!(name)],
            )
            .await?;
        Ok(rows.first().copied().unwrap_or(false))
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ResourceRow>> {
        let rows = self
            .db
            .query_as::<ResourceRow>(
                "SELECT to_jsonb(r) FROM metadata_resources r WHERE r.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up a resource by UUID or by name, then load its fields and
    /// permissions. `id_or_name` is treated as a UUID when it parses as one,
    /// otherwise matched against `metadata_resources.name`.
    pub async fn find(&self, id_or_name: &str) -> Result<Option<ResourceWithRelations>> {
        let resource = if let Ok(id) = Uuid::parse_str(id_or_name) {
            self.get(id).await?
        } else {
            self.db
                .query_as::<ResourceRow>(
                    "SELECT to_jsonb(r) FROM metadata_resources r WHERE r.name = $1",
                    &[json!(id_or_name)],
                )
                .await?
                .into_iter()
                .next()
        };

        let Some(resource) = resource else {
            return Ok(None);
        };

        let fields = self
            .db
            .query_as::<ResourceField>(
                &format!(
                    "{RESOURCE_FIELD_SELECT} WHERE rf.resource_id = $1::uuid ORDER BY f.name) x"
                ),
                &[json!(resource.id)],
            )
            .await?;
        let permissions = self
            .db
            .query_as::<PermissionRow>(
                "SELECT to_jsonb(p) FROM metadata_permissions p \
                 WHERE p.resource_id = $1::uuid ORDER BY p.role, p.action",
                &[json!(resource.id)],
            )
            .await?;

        Ok(Some(ResourceWithRelations {
            resource,
            fields,
            permissions,
        }))
    }

    pub async fn create(&self, input: CreateResource) -> Result<ResourceRow> {
        // Resolve the column defaults here so every param binds as a concrete
        // value — binding a null bool would leave COALESCE's type ambiguous.
        let enabled = input.enabled.unwrap_or(true);
        let read_only = input.read_only.unwrap_or(false);
        let allow_anonymous_access = input.allow_anonymous_access.unwrap_or(false);

        let rows = self
            .db
            .query_as::<ResourceRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_resources
                         (name, description, enabled, read_only, allow_anonymous_access)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.description),
                    json!(enabled),
                    json!(read_only),
                    json!(allow_anonymous_access),
                ],
            )
            .await?;

        let row = rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned())
        })?;

        self.ensure_data_table(&row.name).await?;
        Ok(row)
    }

    /// Create the resource's physical data table and its GIN index, if they
    /// aren't there already.
    ///
    /// Runs after the registry row is committed, the mirror of `delete`'s
    /// ordering: a table with no resource pointing at it is harmless and
    /// recoverable, whereas a resource whose table is missing fails every
    /// read with a 500. The table is created even when the resource is
    /// disabled, so enabling it later needs no further DDL.
    async fn ensure_data_table(&self, name: &str) -> Result<()> {
        let safe = crate::manager::safe_resource_table(name)?;
        self.db
            .execute(&crate::manager::create_table_sql(&safe), &[])
            .await?;
        let (_, index_sql) = crate::manager::data_gin_index_sql(&safe);
        self.db.execute(&index_sql, &[]).await?;
        Ok(())
    }

    pub async fn update(&self, id: Uuid, input: UpdateResource) -> Result<Option<ResourceRow>> {
        let (description_set, description_value) = input.description.into_sql();

        let rows = self
            .db
            .query_as::<ResourceRow>(
                "WITH updated AS (
                     UPDATE metadata_resources SET
                         description            = CASE WHEN $2 THEN $3 ELSE description END,
                         enabled                = COALESCE($4::boolean, enabled),
                         read_only              = COALESCE($5::boolean, read_only),
                         allow_anonymous_access = COALESCE($6::boolean, allow_anonymous_access),
                         updated_at             = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(description_set),
                    json!(description_value),
                    json!(input.enabled),
                    json!(input.read_only),
                    json!(input.allow_anonymous_access),
                ],
            )
            .await?;

        let row = rows.into_iter().next();
        // A resource can reach the registry disabled (the config importer
        // skips DDL for those), so enabling it is the other moment its table
        // becomes necessary.
        if let (Some(row), Some(true)) = (row.as_ref(), input.enabled) {
            self.ensure_data_table(&row.name).await?;
        }
        Ok(row)
    }

    /// Delete the registry row, then drop the resource's physical `_<name>`
    /// data table. Irreversible: once the table is dropped, every row in it
    /// is gone, and a later resource created under the same name gets a
    /// genuinely fresh table instead of resurrecting these rows under its
    /// own (possibly different) permission model.
    ///
    /// The registry row goes first: if the table drop then fails, the worst
    /// case is an orphaned table with no resource pointing at it, never a
    /// live-looking resource whose data secretly belongs to someone else's
    /// permission model.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let Some(resource) = self.get(id).await? else {
            return Ok(false);
        };

        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_resources WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        if deleted.is_empty() {
            // Raced with another delete of the same id; nothing left to drop.
            return Ok(false);
        }

        let safe = safe_table_name(&resource.name);
        self.db
            .execute(&format!(r#"DROP TABLE IF EXISTS "{safe}""#), &[])
            .await?;

        Ok(true)
    }
}
