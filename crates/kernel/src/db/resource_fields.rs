//! Resource↔field binding persistence: the [`ResourceFieldRow`]/[`ResourceField`]
//! shapes and the [`ResourceFields`] repository. A binding carries the
//! per-resource rules (`required`, `sortable`, …) layered onto a shared field
//! definition from `crate::db::fields`.

use std::sync::Arc;

use crate::Result;
use crate::types::Patch;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::fields::{RelationConfig, jsonb_param, relation_config};
use crate::db::{Database, DatabaseError, DatabaseExt};

/// Raw `metadata_resource_fields` row, as persisted.
#[expect(clippy::struct_excessive_bools)] // mirrors the table columns 1:1
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceFieldRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub field_id: Uuid,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub is_unique: bool,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Effective per-resource field: definition ⨝ binding. Same shape as the old
/// (pre-split) `FieldRow`, plus `field_id`; `id` is the binding id and the
/// timestamps are the binding's.
#[expect(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceField {
    pub id: Uuid,
    pub field_id: Uuid,
    pub resource_id: Uuid,
    pub name: String,
    pub field_type: String,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub is_unique: bool,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ResourceField {
    /// Parse `self.relations` if this is a `relation`-typed field; `None` if
    /// not, or if the JSON shape is missing required keys.
    pub fn relation(&self) -> Option<RelationConfig> {
        relation_config(&self.field_type, self.relations.as_ref())
    }
}

/// Base `SELECT` joining a binding onto its definition, producing the
/// [`ResourceField`] shape. Callers append a `WHERE`/`ORDER BY` clause and the
/// closing `) x`. Shared by [`ResourceFields::list`]/[`ResourceFields::get`]
/// and `crate::db::resources::Resources::find` so the two query sites can't drift
/// on the join.
pub(crate) const RESOURCE_FIELD_SELECT: &str = "SELECT to_jsonb(x) FROM (
     SELECT rf.id, rf.field_id, rf.resource_id, f.name, f.field_type,
            rf.required, rf.sortable, rf.searchable, rf.is_unique,
            f.display_name, f.description, f.content_type,
            rf.default_value, f.enum_values, rf.validations, rf.generated_from, f.relations,
            rf.created_at, rf.updated_at
     FROM metadata_resource_fields rf JOIN metadata_fields f ON f.id = rf.field_id";

#[derive(Debug, Clone, Default)]
pub struct AttachField {
    pub resource_id: Uuid,
    pub field_id: Uuid,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
}

impl AttachField {
    /// Map a wire attach body onto persistence once resource/field ids are resolved.
    #[must_use]
    pub fn from_input(
        input: crate::types::AttachFieldInput,
        resource_id: Uuid,
        field_id: Uuid,
    ) -> Self {
        Self {
            resource_id,
            field_id,
            required: input.required,
            sortable: input.sortable,
            searchable: input.searchable,
            is_unique: input.unique,
            default_value: input.default_value,
            validations: input.validations.map(Value::Array),
            generated_from: input.generated_from,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpdateResourceField {
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Patch<Value>,
}

impl From<crate::types::UpdateResourceFieldInput> for UpdateResourceField {
    fn from(input: crate::types::UpdateResourceFieldInput) -> Self {
        Self {
            required: input.required,
            sortable: input.sortable,
            searchable: input.searchable,
            is_unique: input.unique,
            default_value: input.default_value,
            validations: input.validations.map(Value::Array),
            generated_from: input.generated_from,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResourceFieldsFilter {
    pub resource_id: Option<Uuid>,
}

/// Just the `name` column, for resolving a binding's data table.
#[derive(Debug, Deserialize)]
struct ResourceNameRow {
    name: String,
}

#[derive(Clone)]
pub struct ResourceFields {
    db: Arc<dyn Database>,
}

#[allow(clippy::same_name_method)] // mirrored by registry ports
impl ResourceFields {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self, filter: ResourceFieldsFilter) -> Result<Vec<ResourceField>> {
        let rows = if let Some(rid) = filter.resource_id {
            self.db
                .query_as::<ResourceField>(
                    &format!(
                        "{RESOURCE_FIELD_SELECT} WHERE rf.resource_id = $1::uuid ORDER BY f.name) x"
                    ),
                    &[json!(rid)],
                )
                .await?
        } else {
            self.db
                .query_as::<ResourceField>(
                    &format!("{RESOURCE_FIELD_SELECT} ORDER BY rf.resource_id, f.name) x"),
                    &[],
                )
                .await?
        };
        Ok(rows)
    }

    pub async fn get(&self, resource_id: Uuid, field_id: Uuid) -> Result<Option<ResourceField>> {
        let rows = self
            .db
            .query_as::<ResourceField>(
                &format!(
                    "{RESOURCE_FIELD_SELECT} WHERE rf.resource_id = $1::uuid \
                     AND rf.field_id = $2::uuid) x"
                ),
                &[json!(resource_id), json!(field_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn attach(&self, input: AttachField) -> Result<ResourceField> {
        let rows = self
            .db
            .query_as::<ResourceFieldRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_resource_fields
                         (resource_id, field_id, required, sortable, searchable, is_unique,
                          default_value, validations, generated_from)
                     VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6, $7::jsonb, $8::jsonb, $9::jsonb)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.resource_id),
                    json!(input.field_id),
                    json!(input.required.unwrap_or(false)),
                    json!(input.sortable.unwrap_or(false)),
                    json!(input.searchable.unwrap_or(false)),
                    json!(input.is_unique.unwrap_or(false)),
                    jsonb_param(input.default_value.as_ref()),
                    jsonb_param(input.validations.as_ref()),
                    jsonb_param(input.generated_from.as_ref()),
                ],
            )
            .await?;
        let inserted = rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned())
        })?;

        let row = self
            .get(inserted.resource_id, inserted.field_id)
            .await?
            .ok_or_else(|| {
                DatabaseError::Internal("binding vanished right after insert".to_owned())
            })?;

        if crate::db::needs_data_key_index(row.sortable, row.is_unique, &row.field_type) {
            let table = self.resource_name(row.resource_id).await?;
            let (_, sql) = match self.db.dialect() {
                crate::Dialect::Postgres => {
                    crate::db::manager::data_key_index_sql(&table, &row.name, row.is_unique)?
                }
                crate::Dialect::Sqlite => {
                    crate::db::manager::data_key_index_sql_sqlite(&table, &row.name, row.is_unique)?
                }
            };
            self.db.execute(&sql, &[]).await?;
        }
        Ok(row)
    }

    /// The resource's name, needed to target its data table. Errors if the
    /// row vanished between the binding write and this lookup.
    async fn resource_name(&self, resource_id: Uuid) -> Result<String> {
        let rows = self
            .db
            .query_as::<ResourceNameRow>(
                "SELECT to_jsonb(r) FROM metadata_resources r WHERE r.id = $1::uuid",
                &[json!(resource_id)],
            )
            .await?;
        rows.into_iter().next().map(|r| r.name).ok_or_else(|| {
            DatabaseError::Internal(format!("resource {resource_id} not found")).into()
        })
    }

    pub async fn update(
        &self,
        resource_id: Uuid,
        field_id: Uuid,
        input: UpdateResourceField,
    ) -> Result<Option<ResourceField>> {
        let before = self.get(resource_id, field_id).await?;
        let (generated_from_set, generated_from_value) = input.generated_from.into_sql();

        let rows = self
            .db
            .query_as::<ResourceFieldRow>(
                "WITH updated AS (
                     UPDATE metadata_resource_fields SET
                         required       = COALESCE($3::boolean, required),
                         sortable       = COALESCE($4::boolean, sortable),
                         searchable     = COALESCE($5::boolean, searchable),
                         is_unique      = COALESCE($6::boolean, is_unique),
                         default_value  = COALESCE($7::jsonb, default_value),
                         validations    = COALESCE($8::jsonb, validations),
                         generated_from = CASE WHEN $9 THEN $10::jsonb ELSE generated_from END,
                         updated_at     = now()
                     WHERE resource_id = $1::uuid AND field_id = $2::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(resource_id),
                    json!(field_id),
                    json!(input.required),
                    json!(input.sortable),
                    json!(input.searchable),
                    json!(input.is_unique),
                    jsonb_param(input.default_value.as_ref()),
                    jsonb_param(input.validations.as_ref()),
                    json!(generated_from_set),
                    jsonb_param(generated_from_value.as_ref()),
                ],
            )
            .await?;

        if rows.into_iter().next().is_none() {
            return Ok(None);
        }

        let after = self.get(resource_id, field_id).await?;
        if let (Some(before), Some(after)) = (before.as_ref(), after.as_ref()) {
            self.sync_data_key_index(before, after).await?;
        }
        Ok(after)
    }

    /// Bring the binding's jsonb key index in line with its new rules.
    ///
    /// Always drops before recreating when the index is still wanted: the
    /// index name doesn't encode uniqueness, so `CREATE UNIQUE INDEX IF NOT
    /// EXISTS` would silently no-op against an existing non-unique index of
    /// the same name, and turning `unique` on would appear to work while
    /// enforcing nothing.
    async fn sync_data_key_index(
        &self,
        before: &ResourceField,
        after: &ResourceField,
    ) -> Result<()> {
        let wanted_before =
            crate::db::needs_data_key_index(before.sortable, before.is_unique, &before.field_type);
        let wanted_after =
            crate::db::needs_data_key_index(after.sortable, after.is_unique, &after.field_type);

        if (wanted_before, before.is_unique) == (wanted_after, after.is_unique) {
            return Ok(());
        }

        let table = self.resource_name(after.resource_id).await?;
        self.db
            .execute(
                &crate::db::manager::drop_data_key_index_sql(&table, &before.name),
                &[],
            )
            .await?;
        if wanted_after {
            let (_, sql) = match self.db.dialect() {
                crate::Dialect::Postgres => {
                    crate::db::manager::data_key_index_sql(&table, &after.name, after.is_unique)?
                }
                crate::Dialect::Sqlite => crate::db::manager::data_key_index_sql_sqlite(
                    &table,
                    &after.name,
                    after.is_unique,
                )?,
            };
            self.db.execute(&sql, &[]).await?;
        }
        Ok(())
    }

    /// Remove a binding and unconditionally drop its data-key index (mirrors
    /// the CLI's `--purge`): a binding being detached is never coming back
    /// with the same rules, so there's no "wanted" state left to check.
    pub async fn detach(&self, resource_id: Uuid, field_id: Uuid) -> Result<bool> {
        let Some(row) = self.get(resource_id, field_id).await? else {
            return Ok(false);
        };

        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_resource_fields \
                 WHERE resource_id = $1::uuid AND field_id = $2::uuid \
                 RETURNING to_jsonb(id)",
                &[json!(resource_id), json!(field_id)],
            )
            .await?;
        if deleted.is_empty() {
            // Raced with another detach of the same binding; nothing left to drop.
            return Ok(false);
        }

        let table = self.resource_name(row.resource_id).await?;
        self.db
            .execute(
                &crate::db::manager::drop_data_key_index_sql(&table, &row.name),
                &[],
            )
            .await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::ResourceField;
    use crate::db::{Cardinality, RelationConfig};
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn relation_delegates_to_shared_parser() {
        let field = ResourceField {
            id: Uuid::nil(),
            field_id: Uuid::nil(),
            resource_id: Uuid::nil(),
            name: "owner".to_owned(),
            field_type: "relation".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: Some(json!({ "resource": "users", "field": "id", "type": "many-to-one" })),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        assert_eq!(
            field.relation(),
            Some(RelationConfig {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                cardinality: Cardinality::ManyToOne,
                name: None,
            })
        );
    }
}
