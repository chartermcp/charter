//! Field persistence: the [`FieldRow`] shape and the [`Fields`] repository.
//!
//! Persistence goes through the backend-agnostic [`crate::Database`] port (not a
//! concrete `PgPool`), so the same repository runs on the native Postgres binary
//! and the Cloudflare Worker.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use kernel::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt};

#[allow(clippy::struct_excessive_bools)] // mirrors the `fields` table columns 1:1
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

/// Cardinality declared by a `relation`-typed field.
///
/// Exhaustive so the include resolver can match without a string fallback.
/// `Unknown` carries the raw value through for diagnostics; the resolver
/// in v1 only accepts `ManyToOne`.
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
    /// Parse `self.relations` if this is a `relation`-typed field. Returns
    /// `None` when `field_type != "relation"` or when the JSON shape is
    /// missing required keys.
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

/// Outer `Some` = "the caller is updating this column"; inner `Option` carries
/// the value (with `None` = SQL NULL). Plain `Option<T>` is used where there
/// is no meaningful NULL state.
#[allow(clippy::option_option)] // documented 3-state update encoding (see struct doc)
#[derive(Debug, Clone, Default)]
pub struct UpdateField {
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub display_name: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub content_type: Option<Option<String>>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Option<Value>>,
    pub relations: Option<Option<Value>>,
}

#[derive(Debug, Clone, Default)]
pub struct FieldsFilter {
    pub resource_id: Option<Uuid>,
}

/// Encode a jsonb-column value for the [`crate::Database`] port: serialize the
/// JSON to text so it can be bound as a plain string and re-parsed with an
/// explicit `$n::jsonb` cast. The port binds a bare `Value::String`/number/bool
/// as the matching *native* type, which a `jsonb` column would reject — this
/// keeps scalars (e.g. a `default_value` of `42`) round-tripping correctly.
/// `None` becomes a SQL NULL.
fn jsonb_param(value: Option<&Value>) -> Value {
    value.map_or(Value::Null, |v| Value::String(v.to_string()))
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
                    "SELECT to_jsonb(f) FROM fields f \
                     WHERE f.resource_id = $1::uuid ORDER BY f.name",
                    &[json!(rid)],
                )
                .await?
        } else {
            self.db
                .query_as::<FieldRow>(
                    "SELECT to_jsonb(f) FROM fields f ORDER BY f.resource_id, f.name",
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
                "SELECT to_jsonb(f) FROM fields f WHERE f.id = $1::uuid",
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
                     INSERT INTO fields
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

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdateField) -> Result<Option<FieldRow>> {
        let display_name_set = input.display_name.is_some();
        let display_name_value = input.display_name.unwrap_or(None);
        let description_set = input.description.is_some();
        let description_value = input.description.unwrap_or(None);
        let content_type_set = input.content_type.is_some();
        let content_type_value = input.content_type.unwrap_or(None);
        let generated_from_set = input.generated_from.is_some();
        let generated_from_value = input.generated_from.unwrap_or(None);
        let relations_set = input.relations.is_some();
        let relations_value = input.relations.unwrap_or(None);

        let rows = self
            .db
            .query_as::<FieldRow>(
                "WITH updated AS (
                     UPDATE fields SET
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

        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM fields WHERE id = $1::uuid RETURNING to_jsonb(id)",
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
