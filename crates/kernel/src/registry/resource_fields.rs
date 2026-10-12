//! `ResourceFields` — validate-then-persist wrapper over [`crate::db::ResourceFields`],
//! resolving the resource/field path segments (id or name) before delegating
//! to the binding repository.

use std::sync::Arc;

use crate::db::{
    AttachField as DbAttachField, Database, FieldRow, ResourceField, ResourceWithRelations,
    UpdateResourceField as DbUpdateResourceField,
};
use crate::types::{AttachFieldInput, Patch, UpdateResourceFieldInput};
use crate::validation::{ValidationErrors, Validator};
use serde_json::Value;
use uuid::Uuid;

use crate::ledger::Activity;
use crate::registry::RegistryError;
use crate::registry::audit;
use crate::registry::rules::check_binding_shape;

/// Validate-then-persist wrapper over [`crate::db::ResourceFields`].
#[derive(Clone)]
pub struct ResourceFields {
    repo: crate::db::ResourceFields,
    fields: crate::db::Fields,
    resources: crate::db::Resources,
    audit: Option<Activity>,
}

impl ResourceFields {
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: crate::db::ResourceFields::new(Arc::clone(&db)),
            fields: crate::db::Fields::new(Arc::clone(&db)),
            resources: crate::db::Resources::new(db),
            audit: None,
        }
    }

    /// Append ledger rows for later mutations. Reads stay silent.
    #[must_use]
    pub fn with_activity(mut self, activity: Activity) -> Self {
        self.audit = Some(activity);
        self
    }

    /// Resolve a field definition by id or name.
    async fn resolve_field(&self, id_or_name: &str) -> Result<Option<FieldRow>, RegistryError> {
        if let Ok(id) = Uuid::parse_str(id_or_name) {
            Ok(self.fields.get(id).await?)
        } else {
            Ok(self.fields.get_by_name(id_or_name).await?)
        }
    }

    /// Resolve a resource by id or name, together with its current bindings.
    async fn resolve_resource(
        &self,
        id_or_name: &str,
    ) -> Result<Option<ResourceWithRelations>, RegistryError> {
        Ok(self.resources.find(id_or_name).await?)
    }

    /// `None` if `resource` doesn't exist — callers map that to a 404.
    pub async fn list(&self, resource: &str) -> Result<Option<Vec<ResourceField>>, RegistryError> {
        let Some(resource) = self.resolve_resource(resource).await? else {
            return Ok(None);
        };
        Ok(Some(resource.fields))
    }

    /// `None` if either `resource` or `field` doesn't exist, or `field` isn't
    /// bound to `resource`.
    pub async fn get(
        &self,
        resource: &str,
        field: &str,
    ) -> Result<Option<ResourceField>, RegistryError> {
        let Some(resource) = self.resolve_resource(resource).await? else {
            return Ok(None);
        };
        let Some(field) = self.resolve_field(field).await? else {
            return Ok(None);
        };
        Ok(self.repo.get(resource.resource.id, field.id).await?)
    }

    /// Resolve `resource` and `input.field`, validate the binding shape
    /// against the resource's other bound field names, then persist.
    pub async fn attach(
        &self,
        resource: &str,
        input: AttachFieldInput,
    ) -> Result<ResourceField, RegistryError> {
        let Some(resource) = self.resolve_resource(resource).await? else {
            return Err(RegistryError::NotFound);
        };
        let Some(field) = self.resolve_field(&input.field).await? else {
            return Err(RegistryError::NotFound);
        };

        // Advisory, not authoritative: this and the INSERT are separate
        // round-trips, so a race can still hit the real
        // `UNIQUE(resource_id, field_id)` constraint — that's fine, Postgres
        // remains the source of truth. This just gives the common case a
        // clean, immediate 409, synthesizing the same shape
        // `Resources::create` does for a duplicate name.
        if self
            .repo
            .get(resource.resource.id, field.id)
            .await?
            .is_some()
        {
            return Err(RegistryError::Database(crate::db::Error::UniqueViolation {
                constraint: Some("metadata_resource_fields_resource_id_field_id_key".to_owned()),
                detail: Some(format!(
                    "Key (resource_id, field_id)=({}, {}) already exists.",
                    resource.resource.id, field.id
                )),
            }));
        }

        let siblings: Vec<&str> = resource.fields.iter().map(|f| f.name.as_str()).collect();
        let mut v = Validator::new();
        check_binding_shape(
            &mut v,
            input.validations.as_deref(),
            input.generated_from.as_ref(),
            &siblings,
        );
        v.finish()?;

        let row = self
            .repo
            .attach(DbAttachField {
                resource_id: resource.resource.id,
                field_id: field.id,
                required: input.required,
                sortable: input.sortable,
                searchable: input.searchable,
                is_unique: input.unique,
                default_value: input.default_value,
                validations: input.validations.map(Value::Array),
                generated_from: input.generated_from,
            })
            .await?;
        let label = Some(format!("{}.{}", resource.resource.name, row.name));
        audit::wrote(
            self.audit.as_ref(),
            "binding.created",
            "binding",
            row.id,
            label,
            audit::after(&row),
        )
        .await;
        Ok(row)
    }

    /// Resolve `resource` and `field`, validate the *effective* binding shape
    /// (respecting `Patch` semantics for `generated_from`) against the
    /// resource's other bound field names, then apply the patch. `None` means
    /// the resource, the field, or the binding itself doesn't exist.
    pub async fn update(
        &self,
        resource: &str,
        field: &str,
        input: UpdateResourceFieldInput,
    ) -> Result<Option<ResourceField>, RegistryError> {
        let Some(resource) = self.resolve_resource(resource).await? else {
            return Ok(None);
        };
        let Some(field) = self.resolve_field(field).await? else {
            return Ok(None);
        };
        let Some(existing) = self.repo.get(resource.resource.id, field.id).await? else {
            return Ok(None);
        };

        let siblings: Vec<&str> = resource
            .fields
            .iter()
            .filter(|f| f.field_id != field.id)
            .map(|f| f.name.as_str())
            .collect();

        // validations is 2-state (set-or-leave, no clear): absent falls back
        // to the existing binding's value.
        let effective_validations: Option<Vec<Value>> = match &input.validations {
            Some(vs) => Some(vs.clone()),
            None => existing
                .validations
                .as_ref()
                .and_then(|v| v.as_array().cloned()),
        };
        let effective_generated_from: Option<Value> = match &input.generated_from {
            Patch::Set(v) => Some(v.clone()),
            Patch::Clear => None,
            Patch::Unchanged => existing.generated_from.clone(),
        };

        let mut v = Validator::new();
        check_binding_shape(
            &mut v,
            effective_validations.as_deref(),
            effective_generated_from.as_ref(),
            &siblings,
        );
        v.finish()?;

        let row = self
            .repo
            .update(
                resource.resource.id,
                field.id,
                DbUpdateResourceField {
                    required: input.required,
                    sortable: input.sortable,
                    searchable: input.searchable,
                    is_unique: input.unique,
                    default_value: input.default_value,
                    validations: input.validations.map(Value::Array),
                    generated_from: input.generated_from,
                },
            )
            .await?;
        if let Some(row) = &row {
            let label = Some(format!("{}.{}", resource.resource.name, row.name));
            audit::wrote(
                self.audit.as_ref(),
                "binding.updated",
                "binding",
                row.id,
                label,
                audit::after(row),
            )
            .await;
        }
        Ok(row)
    }

    /// `false` if the resource, the field, or the binding itself doesn't
    /// exist.
    pub async fn detach(&self, resource: &str, field: &str) -> Result<bool, RegistryError> {
        let Some(resource) = self.resolve_resource(resource).await? else {
            return Ok(false);
        };
        let Some(field) = self.resolve_field(field).await? else {
            return Ok(false);
        };
        let existing = if self.audit.is_some() {
            self.repo.get(resource.resource.id, field.id).await?
        } else {
            None
        };
        let deleted = self.repo.detach(resource.resource.id, field.id).await?;
        if deleted {
            if let Some(row) = existing {
                let label = Some(format!("{}.{}", resource.resource.name, field.name));
                audit::wrote(
                    self.audit.as_ref(),
                    "binding.deleted",
                    "binding",
                    row.id,
                    label,
                    audit::before(&row),
                )
                .await;
            }
        }
        Ok(deleted)
    }

    /// DB-free validation entry point for `AttachFieldInput`, used by
    /// `crates/config` without a `Database` handle. `siblings` are the names
    /// of the resource's other bound fields.
    pub fn validate_shape(
        input: &AttachFieldInput,
        siblings: &[&str],
    ) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        check_binding_shape(
            &mut v,
            input.validations.as_deref(),
            input.generated_from.as_ref(),
            siblings,
        );
        v.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::types::AttachFieldInput;
    use serde_json::json;

    use super::ResourceFields;

    fn valid() -> AttachFieldInput {
        AttachFieldInput {
            field: "title".to_owned(),
            required: None,
            sortable: None,
            searchable: None,
            unique: None,
            default_value: None,
            validations: None,
            generated_from: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_input() {
        assert!(ResourceFields::validate_shape(&valid(), &[]).is_ok());
    }

    #[test]
    fn rejects_a_validations_entry_without_a_rule_key() {
        let input = AttachFieldInput {
            validations: Some(vec![json!({ "min": 3 })]),
            ..valid()
        };
        let err =
            ResourceFields::validate_shape(&input, &[]).expect_err("missing `rule` key is invalid");
        assert!(
            err.errors.iter().any(|e| e.code == "invalid_rule"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn accepts_a_validations_entry_with_a_rule_key() {
        let input = AttachFieldInput {
            validations: Some(vec![json!({ "rule": "min_length", "value": 3 })]),
            ..valid()
        };
        assert!(ResourceFields::validate_shape(&input, &[]).is_ok());
    }

    #[test]
    fn rejects_generated_from_missing_source_field() {
        let input = AttachFieldInput {
            generated_from: Some(json!({ "template": "{{x}}" })),
            ..valid()
        };
        let err = ResourceFields::validate_shape(&input, &[])
            .expect_err("missing source_field is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "generated_from" && e.code == "invalid_value"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_generated_from_naming_an_unbound_field() {
        let input = AttachFieldInput {
            generated_from: Some(json!({ "source_field": "slug" })),
            ..valid()
        };
        let err = ResourceFields::validate_shape(&input, &["title", "body"])
            .expect_err("slug is not among the siblings");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "generated_from" && e.code == "unknown_source_field"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn accepts_generated_from_naming_a_sibling() {
        let input = AttachFieldInput {
            generated_from: Some(json!({ "source_field": "title", "transform": "slug" })),
            ..valid()
        };
        assert!(ResourceFields::validate_shape(&input, &["title"]).is_ok());
    }
}
