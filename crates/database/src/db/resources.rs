use std::sync::Arc;

use chrono::{DateTime, Utc};
use kernel::types::Patch;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::resource_fields::RESOURCE_FIELD_SELECT;
use crate::db::{
    Database, DatabaseError, DatabaseExt, PermissionRow, ResourceField, Result, Transaction, TransactionExt,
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

impl From<kernel::types::CreateResourceInput> for CreateResource {
    fn from(input: kernel::types::CreateResourceInput) -> Self {
        Self {
            name: input.name,
            description: input.description,
            enabled: input.enabled,
            read_only: input.read_only,
            allow_anonymous_access: input.allow_anonymous_access,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpdateResource {
    pub description: Patch<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

impl From<kernel::types::UpdateResourceInput> for UpdateResource {
    fn from(input: kernel::types::UpdateResourceInput) -> Self {
        Self {
            description: input.description,
            enabled: input.enabled,
            read_only: input.read_only,
            allow_anonymous_access: input.allow_anonymous_access,
        }
    }
}

/// Aggregate read model: resource row plus field bindings and permissions.
///
/// Field *definitions* are a shared catalog, not owned children — only the
/// bindings live here. Authorization-aware projection is done by callers.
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

#[allow(clippy::same_name_method)] // mirrored by registry ports
impl Resources {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self) -> Result<Vec<ResourceRow>> {
        let rows = self
            .db
            .query_as::<ResourceRow>("SELECT to_jsonb(r) FROM metadata_resources r ORDER BY r.name", &[])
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
                &format!("{RESOURCE_FIELD_SELECT} WHERE rf.resource_id = $1::uuid ORDER BY f.name) x"),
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

    /// Insert the registry row and create the resource's physical data table
    /// in one transaction: a resource never exists without the table its reads
    /// depend on, because a failed `CREATE TABLE` rolls the row back with it.
    /// The table is created even when the resource is disabled, so enabling it
    /// later needs no further DDL.
    pub async fn create(&self, input: CreateResource) -> Result<ResourceRow> {
        // Resolve the column defaults here so every param binds as a concrete
        // value — binding a null bool would leave COALESCE's type ambiguous.
        let enabled = input.enabled.unwrap_or(true);
        let read_only = input.read_only.unwrap_or(false);
        let allow_anonymous_access = input.allow_anonymous_access.unwrap_or(false);

        let mut tx = self.db.begin().await?;
        let rows: Vec<ResourceRow> = tx
            .query_as(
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

        let row = rows
            .into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()))?;

        // `auth_users` is a SQL view over `metadata_users` (migration 0012); never
        // CREATE TABLE that name.
        if !crate::is_auth_users_resource(&row.name) {
            ensure_data_table_in(&mut *tx, &row.name).await?;
        }
        tx.commit().await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdateResource) -> Result<Option<ResourceRow>> {
        let (description_set, description_value) = input.description.into_sql();

        let mut tx = self.db.begin().await?;
        let rows: Vec<ResourceRow> = tx
            .query_as(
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
        // becomes necessary. Skip `auth_users` — it is a view, not a table.
        if let (Some(row), Some(true)) = (row.as_ref(), input.enabled)
            && !crate::is_auth_users_resource(&row.name)
        {
            ensure_data_table_in(&mut *tx, &row.name).await?;
        }
        tx.commit().await?;
        Ok(row)
    }

    /// Delete the registry row and drop the resource's physical data table in
    /// one transaction: either both go or neither does, so a failed drop can
    /// never leave an orphaned table for a later same-named resource to adopt
    /// through `CREATE TABLE IF NOT EXISTS`.
    ///
    /// Irreversible — every row in the data table goes with it.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        let rows: Vec<ResourceRow> = tx
            .query_as(
                "DELETE FROM metadata_resources r WHERE r.id = $1::uuid RETURNING to_jsonb(r)",
                &[json!(id)],
            )
            .await?;

        let Some(resource) = rows.into_iter().next() else {
            return Ok(false);
        };

        // Never drop the `auth_users` view from a registry delete — refuse by
        // rolling back (caller should reject deletes of the built-in earlier).
        if crate::is_auth_users_resource(&resource.name) {
            return Err(
                DatabaseError::Internal("refusing to delete the built-in auth_users resource".to_owned()).into(),
            );
        }

        let safe = crate::db::manager::safe_resource_table(&resource.name)?;
        tx.execute(&format!(r#"DROP TABLE IF EXISTS "{safe}""#), &[]).await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// Create the resource's data table and GIN index inside `tx`, if they aren't
/// there already. DDL is transactional when run through this handle, so a
/// failure here takes the caller's registry write down with it.
async fn ensure_data_table_in(tx: &mut dyn Transaction, name: &str) -> Result<()> {
    let safe = crate::db::manager::safe_resource_table(name)?;
    tx.execute(&crate::db::manager::create_table_sql(&safe), &[]).await?;
    let (_, gin_sql) = crate::db::manager::data_gin_index_sql(&safe);
    tx.execute(&gin_sql, &[]).await?;
    Ok(())
}
