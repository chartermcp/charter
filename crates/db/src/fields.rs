//! Field persistence: the [`FieldRow`] shape and the [`Fields`] repository.
//!
//! Persistence goes through the backend-agnostic [`crate::Database`] port (not a
//! concrete `PgPool`), keeping the repository decoupled from the storage backend.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use kernel::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use types::Patch;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt};

#[expect(clippy::struct_excessive_bools)] // mirrors the `fields` table columns 1:1
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldRow {
    pub id: Uuid,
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

/// Just the `name` column, for resolving a field's data table.
#[derive(Debug, Deserialize)]
struct ResourceNameRow {
    name: String,
}

/// Cardinality declared by a `relation`-typed field. `Unknown` carries the raw
/// value through for diagnostics; the v1 resolver only accepts `ManyToOne`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cardinality {
    ManyToOne,
    OneToMany,
    ManyToMany,
    Unknown(String),
}

/// Typed view of `FieldRow.relations` JSON. Built by `FieldRow::relation()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationConfig {
    pub resource: String,
    pub field: String,
    pub cardinality: Cardinality,
}

impl FieldRow {
    /// Parse `self.relations` if this is a `relation`-typed field; `None` if
    /// not, or if the JSON shape is missing required keys.
    pub fn relation(&self) -> Option<RelationConfig> {
        if self.field_type != "relation" {
            return None;
        }
        let obj = self.relations.as_ref()?.as_object()?;
        let resource = obj.get("resource")?.as_str()?.to_owned();
        let field = obj.get("field")?.as_str()?.to_owned();
        let cardinality = match obj.get("type").and_then(Value::as_str) {
            Some("many-to-one") => Cardinality::ManyToOne,
            Some("one-to-many") => Cardinality::OneToMany,
            Some("many-to-many") => Cardinality::ManyToMany,
            Some(other) => Cardinality::Unknown(other.to_owned()),
            None => return None,
        };
        Some(RelationConfig {
            resource,
            field,
            cardinality,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct CreateField {
    pub resource_id: Uuid,
    pub name: String,
    pub field_type: String,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateField {
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub display_name: Patch<String>,
    pub description: Patch<String>,
    pub content_type: Patch<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Patch<Value>,
    pub relations: Patch<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct FieldsFilter {
    pub resource_id: Option<Uuid>,
}

/// Encode a jsonb-column value for the [`crate::Database`] port: objects and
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
pub struct Fields {
    db: Arc<dyn Database>,
}

impl Fields {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self, filter: FieldsFilter) -> Result<Vec<FieldRow>> {
        let rows = if let Some(rid) = filter.resource_id {
            self.db
                .query_as::<FieldRow>(
                    "SELECT to_jsonb(f) FROM metadata_fields f \
                     WHERE f.resource_id = $1::uuid ORDER BY f.name",
                    &[json!(rid)],
                )
                .await?
        } else {
            self.db
                .query_as::<FieldRow>(
                    "SELECT to_jsonb(f) FROM metadata_fields f ORDER BY f.resource_id, f.name",
                    &[],
                )
                .await?
        };
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<FieldRow>> {
        let rows = self
            .db
            .query_as::<FieldRow>(
                "SELECT to_jsonb(f) FROM metadata_fields f WHERE f.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateField) -> Result<FieldRow> {
        // Resolve the boolean defaults here so each param binds as a concrete
        // value; jsonb columns are serialized + cast via `$n::jsonb`.
        let rows = self
            .db
            .query_as::<FieldRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_fields
                         (resource_id, name, field_type, required, sortable, searchable,
                          is_unique, display_name, description, content_type, default_value,
                          enum_values, validations, generated_from, relations)
                     VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                             $11::jsonb, $12::jsonb, $13::jsonb, $14::jsonb, $15::jsonb)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.resource_id),
                    json!(input.name),
                    json!(input.field_type),
                    json!(input.required.unwrap_or(false)),
                    json!(input.sortable.unwrap_or(false)),
                    json!(input.searchable.unwrap_or(false)),
                    json!(input.is_unique.unwrap_or(false)),
                    json!(input.display_name),
                    json!(input.description),
                    json!(input.content_type),
                    jsonb_param(input.default_value.as_ref()),
                    jsonb_param(input.enum_values.as_ref()),
                    jsonb_param(input.validations.as_ref()),
                    jsonb_param(input.generated_from.as_ref()),
                    jsonb_param(input.relations.as_ref()),
                ],
            )
            .await?;

        let row = rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned())
        })?;

        if crate::needs_data_key_index(row.sortable, row.is_unique, &row.field_type) {
            let table = self.resource_name(row.resource_id).await?;
            let (_, sql) = crate::manager::data_key_index_sql(&table, &row.name, row.is_unique)?;
            self.db.execute(&sql, &[]).await?;
        }
        Ok(row)
    }

    /// The resource's name, needed to target its data table. Errors if the
    /// row vanished between the field insert and this lookup.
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

    pub async fn update(&self, id: Uuid, input: UpdateField) -> Result<Option<FieldRow>> {
        let before = self.get(id).await?;
        let (display_name_set, display_name_value) = input.display_name.into_sql();
        let (description_set, description_value) = input.description.into_sql();
        let (content_type_set, content_type_value) = input.content_type.into_sql();
        let (generated_from_set, generated_from_value) = input.generated_from.into_sql();
        let (relations_set, relations_value) = input.relations.into_sql();

        let rows = self
            .db
            .query_as::<FieldRow>(
                "WITH updated AS (
                     UPDATE metadata_fields SET
                         field_type     = COALESCE($2, field_type),
                         required       = COALESCE($3::boolean, required),
                         sortable       = COALESCE($4::boolean, sortable),
                         searchable     = COALESCE($5::boolean, searchable),
                         is_unique      = COALESCE($6::boolean, is_unique),
                         display_name   = CASE WHEN $7 THEN $8 ELSE display_name END,
                         description    = CASE WHEN $9 THEN $10 ELSE description END,
                         content_type   = CASE WHEN $11 THEN $12 ELSE content_type END,
                         default_value  = COALESCE($13::jsonb, default_value),
                         enum_values    = COALESCE($14::jsonb, enum_values),
                         validations    = COALESCE($15::jsonb, validations),
                         generated_from = CASE WHEN $16 THEN $17::jsonb ELSE generated_from END,
                         relations      = CASE WHEN $18 THEN $19::jsonb ELSE relations END,
                         updated_at     = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(input.field_type),
                    json!(input.required),
                    json!(input.sortable),
                    json!(input.searchable),
                    json!(input.is_unique),
                    json!(display_name_set),
                    json!(display_name_value),
                    json!(description_set),
                    json!(description_value),
                    json!(content_type_set),
                    json!(content_type_value),
                    jsonb_param(input.default_value.as_ref()),
                    jsonb_param(input.enum_values.as_ref()),
                    jsonb_param(input.validations.as_ref()),
                    json!(generated_from_set),
                    jsonb_param(generated_from_value.as_ref()),
                    json!(relations_set),
                    jsonb_param(relations_value.as_ref()),
                ],
            )
            .await?;

        let row = rows.into_iter().next();
        if let (Some(before), Some(after)) = (before.as_ref(), row.as_ref()) {
            self.sync_data_key_index(before, after).await?;
        }
        Ok(row)
    }

    /// Bring the field's jsonb key index in line with its new definition.
    ///
    /// Always drops before recreating when the index is still wanted: the
    /// index name doesn't encode uniqueness, so `CREATE UNIQUE INDEX IF NOT
    /// EXISTS` would silently no-op against an existing non-unique index of
    /// the same name, and turning `unique` on would appear to work while
    /// enforcing nothing.
    async fn sync_data_key_index(&self, before: &FieldRow, after: &FieldRow) -> Result<()> {
        let wanted_before =
            crate::needs_data_key_index(before.sortable, before.is_unique, &before.field_type);
        let wanted_after =
            crate::needs_data_key_index(after.sortable, after.is_unique, &after.field_type);

        if (wanted_before, before.is_unique) == (wanted_after, after.is_unique) {
            return Ok(());
        }

        let table = self.resource_name(after.resource_id).await?;
        self.db
            .execute(
                &crate::manager::drop_data_key_index_sql(&table, &before.name),
                &[],
            )
            .await?;
        if wanted_after {
            let (_, sql) =
                crate::manager::data_key_index_sql(&table, &after.name, after.is_unique)?;
            self.db.execute(&sql, &[]).await?;
        }
        Ok(())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_fields WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::{Cardinality, FieldRow, RelationConfig};
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    fn relation_row(field_type: &str, relations: Option<serde_json::Value>) -> FieldRow {
        FieldRow {
            id: Uuid::nil(),
            resource_id: Uuid::nil(),
            name: "x".to_owned(),
            field_type: field_type.to_owned(),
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
            relations,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn parses_many_to_one() {
        let f = relation_row(
            "relation",
            Some(json!({ "resource": "users", "field": "id", "type": "many-to-one" })),
        );
        assert_eq!(
            f.relation(),
            Some(RelationConfig {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                cardinality: Cardinality::ManyToOne,
            })
        );
    }

    #[test]
    fn unknown_cardinality_kept_for_diagnostics() {
        let f = relation_row(
            "relation",
            Some(json!({ "resource": "u", "field": "id", "type": "weird" })),
        );
        let rel = f.relation().expect("parses");
        assert_eq!(rel.cardinality, Cardinality::Unknown("weird".to_owned()));
    }

    #[test]
    fn non_relation_field_returns_none() {
        let f = relation_row(
            "string",
            Some(json!({ "resource": "u", "field": "id", "type": "many-to-one" })),
        );
        assert_eq!(f.relation(), None);
    }

    #[test]
    fn missing_keys_return_none() {
        let f = relation_row("relation", Some(json!({ "resource": "u" })));
        assert_eq!(f.relation(), None);
    }

    #[test]
    fn null_relations_returns_none() {
        let f = relation_row("relation", None);
        assert_eq!(f.relation(), None);
    }
}
