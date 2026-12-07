//! Field-definition persistence: the [`FieldRow`] shape and the [`Fields`]
//! repository. A definition is reusable across resources; per-resource rules
//! live on the binding in `crate::db::resource_fields`.
//!
//! Persistence goes through the backend-agnostic [`crate::db::Database`] port (not a
//! concrete `PgPool`), keeping the repository decoupled from the storage backend.

use std::sync::Arc;

use crate::Result;
use chrono::{DateTime, Utc};
use kernel::types::Patch;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldRow {
    pub id: Uuid,
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Cardinality declared by a `relation`-typed field. `Unknown` carries the raw
/// value through for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cardinality {
    ManyToOne,
    OneToOne,
    OneToMany,
    ManyToMany,
    Unknown(String),
}

/// Soft-delete policy for the related (target) row of a local-FK relation.
///
/// Declared as `relations.onDelete` in config. Omitting the key is
/// [`OnDelete::Cascade`]. `Unknown` keeps an invalid wire value for
/// [`crate::registry::rules::check_field_shape`] to reject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnDelete {
    /// Soft-delete every live row whose FK points at the deleted target.
    Cascade,
    /// Refuse the target delete while live dependents exist (HTTP 409).
    Restrict,
    /// Leave dependents alone (pre-cascade default).
    None,
    Unknown(String),
}

impl OnDelete {
    /// Parse a wire `onDelete` value. `None` means the key was omitted → cascade.
    #[must_use]
    pub fn parse(raw: Option<&str>) -> Self {
        match raw {
            None | Some("cascade") => Self::Cascade,
            Some("restrict") => Self::Restrict,
            Some("none") => Self::None,
            Some(other) => Self::Unknown(other.to_owned()),
        }
    }

    /// Wire label, or `None` when this is the default (cascade) so exports can omit it.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Cascade => None,
            Self::Restrict => Some("restrict"),
            Self::None => Some("none"),
            Self::Unknown(other) => Some(other.as_str()),
        }
    }

    /// True when deleting the target should soft-delete dependents.
    #[must_use]
    pub const fn cascades(&self) -> bool {
        matches!(self, Self::Cascade)
    }

    /// True when deleting the target must fail while dependents exist.
    #[must_use]
    pub const fn restricts(&self) -> bool {
        matches!(self, Self::Restrict)
    }
}

impl Cardinality {
    /// True when this resource stores a single foreign-key UUID in `data`.
    #[must_use]
    pub const fn stores_local_fk(&self) -> bool {
        matches!(self, Self::ManyToOne | Self::OneToOne)
    }

    /// True when linkage is a JSON:API to-many list.
    #[must_use]
    pub const fn is_to_many(&self) -> bool {
        matches!(self, Self::OneToMany | Self::ManyToMany)
    }

    /// Wire label used in `relations.type` and `OpenAPI`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::ManyToOne => "many-to-one",
            Self::OneToOne => "one-to-one",
            Self::OneToMany => "one-to-many",
            Self::ManyToMany => "many-to-many",
            Self::Unknown(other) => other.as_str(),
        }
    }
}

/// Typed view of a field's `relations` JSON. Built by [`relation_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationConfig {
    pub resource: String,
    pub field: String,
    pub cardinality: Cardinality,
    /// Optional include alias (`?include=author` instead of the field name).
    pub name: Option<String>,
    /// Soft-delete policy when the related row is deleted. Defaults to cascade.
    pub on_delete: OnDelete,
}

/// Parse `relations` if `field_type` is `relation`; `None` if not, or if the
/// JSON shape is missing required keys. Shared by `FieldRow::relation()` and
/// `ResourceField::relation()` so the two views can't drift on the parse.
pub(crate) fn relation_config(field_type: &str, relations: Option<&Value>) -> Option<RelationConfig> {
    if field_type != "relation" {
        return None;
    }
    let obj = relations?.as_object()?;
    let resource = obj.get("resource")?.as_str()?.to_owned();
    // Target field defaults to `id` when omitted in config or older rows.
    let field = obj.get("field").and_then(Value::as_str).unwrap_or("id").to_owned();
    let cardinality = match obj.get("type").and_then(Value::as_str) {
        Some("many-to-one") => Cardinality::ManyToOne,
        Some("one-to-one") => Cardinality::OneToOne,
        Some("one-to-many") => Cardinality::OneToMany,
        Some("many-to-many") => Cardinality::ManyToMany,
        Some(other) => Cardinality::Unknown(other.to_owned()),
        None => return None,
    };
    // Accept camelCase (config/TOML) and snake_case (older hand-written JSON).
    let on_delete_raw = obj
        .get("onDelete")
        .or_else(|| obj.get("on_delete"))
        .and_then(Value::as_str);
    Some(RelationConfig {
        resource,
        field,
        cardinality,
        name: obj.get("name").and_then(Value::as_str).map(str::to_owned),
        on_delete: OnDelete::parse(on_delete_raw),
    })
}

impl FieldRow {
    /// Parse `self.relations` if this is a `relation`-typed field; `None` if
    /// not, or if the JSON shape is missing required keys.
    pub fn relation(&self) -> Option<RelationConfig> {
        relation_config(&self.field_type, self.relations.as_ref())
    }
}

#[derive(Debug, Clone, Default)]
pub struct CreateField {
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
}

impl TryFrom<kernel::types::CreateFieldInput> for CreateField {
    type Error = serde_json::Error;

    fn try_from(input: kernel::types::CreateFieldInput) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            name: input.name,
            field_type: input.field_type,
            display_name: input.display_name,
            description: input.description,
            content_type: input.content_type,
            enum_values: input.enum_values.map(serde_json::to_value).transpose()?,
            relations: input.relations,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpdateField {
    pub field_type: Option<String>,
    pub display_name: Patch<String>,
    pub description: Patch<String>,
    pub content_type: Patch<String>,
    pub enum_values: Option<Value>,
    pub relations: Patch<Value>,
}

impl TryFrom<kernel::types::UpdateFieldInput> for UpdateField {
    type Error = serde_json::Error;

    fn try_from(input: kernel::types::UpdateFieldInput) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            field_type: input.field_type,
            display_name: input.display_name,
            description: input.description,
            content_type: input.content_type,
            enum_values: input.enum_values.map(serde_json::to_value).transpose()?,
            relations: input.relations,
        })
    }
}

/// Encode a jsonb-column value for the [`crate::db::Database`] port: objects and
/// arrays already bind natively as jsonb, so only scalars need the
/// `$n::jsonb` round trip through text. `None` becomes SQL NULL.
pub(crate) fn jsonb_param(value: Option<&Value>) -> Value {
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

#[allow(clippy::same_name_method)] // mirrored by registry ports
impl Fields {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list(&self) -> Result<Vec<FieldRow>> {
        let rows = self
            .db
            .query_as::<FieldRow>("SELECT to_jsonb(f) FROM metadata_fields f ORDER BY f.name", &[])
            .await?;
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

    pub async fn get_by_name(&self, name: &str) -> Result<Option<FieldRow>> {
        let rows = self
            .db
            .query_as::<FieldRow>(
                "SELECT to_jsonb(f) FROM metadata_fields f WHERE f.name = $1",
                &[json!(name)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Number of resource bindings referencing this field definition. Used to
    /// gate a `type` change or a delete on an otherwise-bound field.
    pub async fn binding_count(&self, id: Uuid) -> Result<u64> {
        let rows = self
            .db
            .query_as::<i64>(
                "SELECT to_jsonb(count(*)) FROM metadata_resource_fields WHERE field_id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.first().copied().unwrap_or(0).try_into().unwrap_or(0))
    }

    pub async fn create(&self, input: CreateField) -> Result<FieldRow> {
        let rows = self
            .db
            .query_as::<FieldRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_fields
                         (name, field_type, display_name, description, content_type,
                          enum_values, relations)
                     VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7::jsonb)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.field_type),
                    json!(input.display_name),
                    json!(input.description),
                    json!(input.content_type),
                    jsonb_param(input.enum_values.as_ref()),
                    jsonb_param(input.relations.as_ref()),
                ],
            )
            .await?;

        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into())
    }

    pub async fn update(&self, id: Uuid, input: UpdateField) -> Result<Option<FieldRow>> {
        let (display_name_set, display_name_value) = input.display_name.into_sql();
        let (description_set, description_value) = input.description.into_sql();
        let (content_type_set, content_type_value) = input.content_type.into_sql();
        let (relations_set, relations_value) = input.relations.into_sql();

        let rows = self
            .db
            .query_as::<FieldRow>(
                "WITH updated AS (
                     UPDATE metadata_fields SET
                         field_type   = COALESCE($2, field_type),
                         display_name = CASE WHEN $3 THEN $4 ELSE display_name END,
                         description  = CASE WHEN $5 THEN $6 ELSE description END,
                         content_type = CASE WHEN $7 THEN $8 ELSE content_type END,
                         enum_values  = COALESCE($9::jsonb, enum_values),
                         relations    = CASE WHEN $10 THEN $11::jsonb ELSE relations END,
                         updated_at   = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(input.field_type),
                    json!(display_name_set),
                    json!(display_name_value),
                    json!(description_set),
                    json!(description_value),
                    json!(content_type_set),
                    json!(content_type_value),
                    jsonb_param(input.enum_values.as_ref()),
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
                "DELETE FROM metadata_fields WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    /// Field definitions whose `relations.resource` names `resource`.
    pub async fn targeting_resource(&self, resource: &str) -> Result<Vec<FieldRow>> {
        let rows = self
            .db
            .query_as::<FieldRow>(
                "SELECT to_jsonb(f) FROM metadata_fields f
                 WHERE f.field_type = 'relation'
                   AND f.relations->>'resource' = $1
                 ORDER BY f.name",
                &[json!(resource)],
            )
            .await?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{Cardinality, FieldRow, OnDelete, RelationConfig};
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    fn relation_row(field_type: &str, relations: Option<serde_json::Value>) -> FieldRow {
        FieldRow {
            id: Uuid::nil(),
            name: "x".to_owned(),
            field_type: field_type.to_owned(),
            display_name: None,
            description: None,
            content_type: None,
            enum_values: None,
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
                name: None,
                on_delete: OnDelete::Cascade,
            })
        );
    }

    #[test]
    fn defaults_missing_field_to_id_and_parses_one_to_one() {
        let f = relation_row(
            "relation",
            Some(json!({ "resource": "profiles", "type": "one-to-one" })),
        );
        assert_eq!(
            f.relation(),
            Some(RelationConfig {
                resource: "profiles".to_owned(),
                field: "id".to_owned(),
                cardinality: Cardinality::OneToOne,
                name: None,
                on_delete: OnDelete::Cascade,
            })
        );
    }

    #[test]
    fn parses_on_delete_none_and_restrict() {
        let none = relation_row(
            "relation",
            Some(json!({
                "resource": "channels",
                "type": "many-to-one",
                "onDelete": "none"
            })),
        );
        assert_eq!(none.relation().expect("parses").on_delete, OnDelete::None);

        let restrict = relation_row(
            "relation",
            Some(json!({
                "resource": "channels",
                "type": "many-to-one",
                "on_delete": "restrict"
            })),
        );
        assert_eq!(restrict.relation().expect("parses").on_delete, OnDelete::Restrict);
    }

    #[test]
    fn unknown_on_delete_kept_for_diagnostics() {
        let f = relation_row(
            "relation",
            Some(json!({
                "resource": "channels",
                "type": "many-to-one",
                "onDelete": "setNull"
            })),
        );
        assert_eq!(
            f.relation().expect("parses").on_delete,
            OnDelete::Unknown("setNull".to_owned())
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
