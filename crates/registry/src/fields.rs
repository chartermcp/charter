//! `Fields` — validate-then-persist wrapper over [`db::Fields`].

use std::sync::Arc;

use db::{
    CreateField as DbCreateField, Database, FieldRow, FieldsFilter, UpdateField as DbUpdateField,
};
use serde_json::Value;
use types::{CreateFieldInput, FieldType, UpdateFieldInput};
use uuid::Uuid;
use validation::rules::{identifier, max_length, one_of, required_str};
use validation::{ValidationErrors, Validator};

use crate::RegistryError;
use crate::rules::{LONG_TEXT_MAX, NAME_MAX, SHORT_TEXT_MAX, check_field_shape};

/// Validate-then-persist wrapper over [`db::Fields`].
///
/// Mirrors `db::Fields`'s naming and `::new(db: Arc<dyn Database>)`
/// constructor shape, so a call site migrating from `db::Fields` to this
/// type only needs to change a `use`.
#[derive(Clone)]
pub struct Fields {
    repo: db::Fields,
}

impl Fields {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: db::Fields::new(db),
        }
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn list(&self, filter: FieldsFilter) -> Result<Vec<FieldRow>, RegistryError> {
        Ok(self.repo.list(filter).await?)
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn get(&self, id: Uuid) -> Result<Option<FieldRow>, RegistryError> {
        Ok(self.repo.get(id).await?)
    }

    /// Validate `input`, shape the jsonb columns, then insert.
    pub async fn create(&self, input: CreateFieldInput) -> Result<FieldRow, RegistryError> {
        Self::validate_create(&input)?;

        let enum_values = input.enum_values.map(serde_json::to_value).transpose()?;
        let validations = input.validations.map(Value::Array);

        let row = self
            .repo
            .create(DbCreateField {
                resource_id: input.resource_id,
                name: input.name,
                field_type: input.field_type,
                required: input.required,
                sortable: input.sortable,
                searchable: input.searchable,
                is_unique: input.unique,
                display_name: input.display_name,
                description: input.description,
                content_type: input.content_type,
                default_value: input.default_value,
                enum_values,
                validations,
                generated_from: input.generated_from,
                relations: input.relations,
            })
            .await?;
        Ok(row)
    }

    /// Validate `input` against the field's *effective* type (the row's
    /// current type unless the patch changes it — see the module-level note
    /// on `check_field_shape`), shape the jsonb columns, then apply the
    /// patch. `None` means no row matched `id`, preserving the handler's
    /// existing 404 behavior.
    ///
    /// This needs a read (unlike every other `create`/`update` in this
    /// crate, which are pure validate-then-write) because `enum_values` and
    /// `relations` must be checked against whatever type the row will
    /// actually have *after* the write, not just the type named in this
    /// particular PATCH body.
    pub async fn update(
        &self,
        id: Uuid,
        input: UpdateFieldInput,
    ) -> Result<Option<FieldRow>, RegistryError> {
        let Some(existing) = self.repo.get(id).await? else {
            return Ok(None);
        };
        let effective_type: &str = input.field_type.as_deref().unwrap_or(&existing.field_type);

        let mut v = Validator::new();
        if let Some(t) = &input.field_type {
            v.check("type", &t.as_str(), |s| one_of(s, FieldType::ALL));
        }

        // enum_values is 2-state (matches db::UpdateField: set-or-leave, no
        // clear) — an absent key falls back to whatever the row already has.
        let effective_enum_values: Option<Vec<String>> = match &input.enum_values {
            Some(vs) => Some(vs.clone()),
            None => existing
                .enum_values
                .as_ref()
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        };
        // relations is 3-state. `Some(None)` is an explicit clear-to-NULL,
        // so the effective value is `None` even when the effective type is
        // `relation` — which correctly surfaces "relations required" rather
        // than silently keeping stale relations data.
        let effective_relations: Option<Value> = match &input.relations {
            Some(Some(v)) => Some(v.clone()),
            Some(None) => None,
            None => existing.relations.clone(),
        };
        check_field_shape(
            &mut v,
            effective_type,
            effective_enum_values.as_deref(),
            effective_relations.as_ref(),
        );

        // Closes a gap versus the original `UpdateFieldInput::validate`,
        // which only checked `type` on the update path: `display_name`,
        // `description`, and `content_type` now get the same max_length
        // enforcement create already applies.
        if let Some(Some(d)) = &input.display_name {
            v.check("display_name", &d.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        if let Some(Some(d)) = &input.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        if let Some(Some(ct)) = &input.content_type {
            v.check("content_type", &ct.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        v.finish()?;

        let enum_values = input.enum_values.map(serde_json::to_value).transpose()?;
        let validations = input.validations.map(Value::Array);

        let row = self
            .repo
            .update(
                id,
                DbUpdateField {
                    field_type: input.field_type,
                    required: input.required,
                    sortable: input.sortable,
                    searchable: input.searchable,
                    is_unique: input.unique,
                    display_name: input.display_name,
                    description: input.description,
                    content_type: input.content_type,
                    default_value: input.default_value,
                    enum_values,
                    validations,
                    generated_from: input.generated_from,
                    relations: input.relations,
                },
            )
            .await?;
        Ok(row)
    }

    /// Plain passthrough — nothing to validate about deleting by id.
    pub async fn delete(&self, id: Uuid) -> Result<bool, RegistryError> {
        Ok(self.repo.delete(id).await?)
    }

    /// DB-free validation entry point for `CreateFieldInput`.
    ///
    /// Lets `crates/config` validate a field before running its own upsert
    /// SQL, without a `Database` handle. Skips the `type` `one_of` check
    /// that [`Self::validate_create`] applies: config builds `field_type`
    /// from its own closed `config::types::FieldType` enum (see
    /// `crates/config/src/types.rs`), which the YAML/TOML parser already
    /// rejects an unknown variant for — re-checking a value that can only
    /// ever be valid would just be redundant work on every import.
    pub fn validate_shape(input: &CreateFieldInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_shape_errors(&mut v, input);
        v.finish()
    }

    /// The HTTP/MCP-facing validation `create` uses: everything
    /// [`Self::validate_shape`] checks, plus the `type` `one_of` check that
    /// only applies when `field_type` arrives as an unconstrained wire
    /// string (see `types::FieldType`'s doc for why it stays a `String`
    /// rather than a typed enum at the DTO level).
    fn validate_create(input: &CreateFieldInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("type", &input.field_type.as_str(), |s| {
            one_of(s, FieldType::ALL)
        });
        push_shape_errors(&mut v, input);
        v.finish()
    }
}

/// Rule list shared by [`Fields::validate_shape`] and
/// [`Fields::validate_create`], factored out so the two never drift apart.
fn push_shape_errors(v: &mut Validator, input: &CreateFieldInput) {
    v.check("name", &input.name.as_str(), |s| required_str(s))
        .check("name", &input.name.as_str(), |s| max_length(s, NAME_MAX))
        .check("name", &input.name.as_str(), |s| identifier(s));

    check_field_shape(
        v,
        &input.field_type,
        input.enum_values.as_deref(),
        input.relations.as_ref(),
    );

    if let Some(d) = &input.display_name {
        v.check("display_name", &d.as_str(), |s| {
            max_length(s, SHORT_TEXT_MAX)
        });
    }
    if let Some(d) = &input.description {
        v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
    }
    if let Some(ct) = &input.content_type {
        v.check("content_type", &ct.as_str(), |s| {
            max_length(s, SHORT_TEXT_MAX)
        });
    }
}

#[cfg(test)]
mod tests {
    use types::CreateFieldInput;
    use uuid::Uuid;

    use super::Fields;

    fn valid() -> CreateFieldInput {
        CreateFieldInput {
            resource_id: Uuid::nil(),
            name: "title".to_owned(),
            field_type: "string".to_owned(),
            required: None,
            sortable: None,
            searchable: None,
            unique: None,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_input() {
        assert!(Fields::validate_shape(&valid()).is_ok());
    }

    #[test]
    fn rejects_blank_name() {
        let input = CreateFieldInput {
            name: "   ".to_owned(),
            ..valid()
        };
        let err = Fields::validate_shape(&input).expect_err("blank name is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "required"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_over_length_name() {
        let input = CreateFieldInput {
            name: "a".repeat(64),
            ..valid()
        };
        let err = Fields::validate_shape(&input).expect_err("64 chars exceeds NAME_MAX");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "max_length"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_non_identifier_name() {
        let input = CreateFieldInput {
            name: "title-field".to_owned(),
            ..valid()
        };
        let err = Fields::validate_shape(&input).expect_err("hyphen is not identifier-safe");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "invalid_identifier"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_over_length_description() {
        let input = CreateFieldInput {
            description: Some("a".repeat(4097)),
            ..valid()
        };
        let err = Fields::validate_shape(&input).expect_err("4097 chars exceeds LONG_TEXT_MAX");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "description" && e.code == "max_length"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn validate_shape_skips_the_type_one_of_check() {
        // An out-of-vocabulary `field_type` would fail `Fields::create`'s
        // internal `validate_create` (via the `type` one_of check) but is
        // accepted by `validate_shape`, since config guarantees a valid type
        // before it ever gets here.
        let input = CreateFieldInput {
            field_type: "not-a-real-type".to_owned(),
            ..valid()
        };
        assert!(Fields::validate_shape(&input).is_ok());
    }
}
