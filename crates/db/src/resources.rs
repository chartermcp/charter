use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, FieldRow, PermissionRow, Result};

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
        let rows = self
            .db
            .query_as::<ResourceRow>("SELECT to_jsonb(r) FROM resources r ORDER BY r.name", &[])
            .await?;
        Ok(rows)
    }

    pub async fn exists_by_name(&self, name: &str) -> Result<bool> {
        let rows = self
            .db
            .query_as::<bool>(
                "SELECT to_jsonb(EXISTS (SELECT 1 FROM resources WHERE name = $1))",
                &[json!(name)],
            )
            .await?;
        Ok(rows.first().copied().unwrap_or(false))
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ResourceRow>> {
        let rows = self
            .db
            .query_as::<ResourceRow>(
                "SELECT to_jsonb(r) FROM resources r WHERE r.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up a resource by UUID or by name, then load its fields and
    /// permissions. `id_or_name` is treated as a UUID when it parses as one;
    /// otherwise it's matched against `resources.name`. Returns `None` if no
    /// resource matches.
    pub async fn find(&self, id_or_name: &str) -> Result<Option<ResourceWithRelations>> {
        let resource = if let Ok(id) = Uuid::parse_str(id_or_name) {
            self.get(id).await?
        } else {
            self.db
                .query_as::<ResourceRow>(
                    "SELECT to_jsonb(r) FROM resources r WHERE r.name = $1",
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
            .query_as::<FieldRow>(
                "SELECT to_jsonb(f) FROM fields f WHERE f.resource_id = $1::uuid ORDER BY f.name",
                &[json!(resource.id)],
            )
            .await?;
        let permissions = self
            .db
            .query_as::<PermissionRow>(
                "SELECT to_jsonb(p) FROM permissions p \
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
                     INSERT INTO resources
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

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdateResource) -> Result<Option<ResourceRow>> {
        let description_set = input.description.is_some();
        let description_value = input.description.unwrap_or(None);

        let rows = self
            .db
            .query_as::<ResourceRow>(
                "WITH updated AS (
                     UPDATE resources SET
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

        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM resources WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
