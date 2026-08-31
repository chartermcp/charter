//! `Fields` — validate-then-persist wrapper over [`db::Fields`].

use std::sync::Arc;

use db::{
    CreateField as DbCreateField, Database, FieldRow, FieldsFilter, UpdateField as DbUpdateField,
};
use serde_json::Value;
use types::{CreateFieldInput, FieldType, Patch, UpdateFieldInput};
use uuid::Uuid;
use validation::rules::{identifier, max_length, one_of, required_str};
use validation::{ValidationErrors, Validator};

use crate::RegistryError;
use crate::rules::{
    LONG_TEXT_MAX, NAME_MAX, SHORT_TEXT_MAX, check_field_shape, is_standard_column,
};

/// Validate-then-persist wrapper over [`db::Fields`].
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
    /// current type unless the patch changes it), shape the jsonb columns,
    /// then apply the patch. `None` means no row matched `id`.
    ///
    /// Needs a read first (unlike other `create`/`update` methods here)
    /// because `enum_values`/`relations` must be checked against the type
    /// the row will have *after* the write.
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

        // enum_values is 2-state (set-or-leave, no clear): absent falls back
        // to the existing row value.
        let effective_enum_values: Option<Vec<String>> = match &input.enum_values {
            Some(vs) => Some(vs.clone()),
            None => existing
                .enum_values
                .as_ref()
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        };
        // relations is 3-state: `Clear` is an explicit clear-to-NULL, so it
        // stays `None` even for an effective `relation` type, correctly
        // surfacing "relations required" instead of keeping stale data.
        let effective_relations: Option<Value> = match &input.relations {
            Patch::Set(v) => Some(v.clone()),
            Patch::Clear => None,
            Patch::Unchanged => existing.relations.clone(),
        };
        check_field_shape(
            &mut v,
            effective_type,
            effective_enum_values.as_deref(),
            effective_relations.as_ref(),
        );

        if let Some(d) = input.display_name.as_set() {
            v.check("display_name", &d.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        if let Some(d) = input.description.as_set() {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        if let Some(ct) = input.content_type.as_set() {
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

    /// DB-free validation entry point for `CreateFieldInput`, used by
    /// `crates/config` without a `Database` handle. Skips the `type`
    /// `one_of` check since config's own enum already guarantees validity.
    pub fn validate_shape(input: &CreateFieldInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_shape_errors(&mut v, input);
        v.finish()
    }

    /// HTTP/MCP-facing validation: everything [`Self::validate_shape`]
    /// checks, plus the `type` `one_of` check against unconstrained wire
    /// input.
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
    if is_standard_column(&input.name) {
        v.push(
            "name",
            "reserved",
            format!(
                "`{}` is one of the row's own columns, so a field of that name would be \
                 stored but never read back",
                input.name
            ),
        );
    }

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
    fn rejects_a_field_named_after_one_of_the_rows_own_columns() {
        for reserved in ["id", "created_at", "updated_at", "deleted_at", "data"] {
            let input = CreateFieldInput {
                name: reserved.to_owned(),
                ..valid()
            };

            let err = Fields::validate_shape(&input)
                .expect_err("a field named after a column is never read back");

            assert!(
                err.errors
                    .iter()
                    .any(|e| e.field == "name" && e.code == "reserved"),
                "{reserved}: {:?}",
                err.errors
            );
        }
    }

    #[test]
    fn accepts_a_field_name_that_merely_contains_a_column_name() {
        let input = CreateFieldInput {
            name: "created_at_source".to_owned(),
            ..valid()
        };

        assert!(Fields::validate_shape(&input).is_ok());
    }

    #[test]
    fn validate_shape_skips_the_type_one_of_check() {
        let input = CreateFieldInput {
            field_type: "not-a-real-type".to_owned(),
            ..valid()
        };
        assert!(Fields::validate_shape(&input).is_ok());
    }

    #[test]
    fn validate_create_rejects_invalid_type() {
        let input = CreateFieldInput {
            field_type: "spaceship".to_owned(),
            ..valid()
        };
        let err = Fields::validate_create(&input).expect_err("out-of-vocabulary type is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "type" && e.code == "invalid_value"),
            "{:?}",
            err.errors
        );
    }
}
