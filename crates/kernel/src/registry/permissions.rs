//! `Permissions` — validate-then-persist wrapper over [`crate::db::Permissions`].

use std::sync::Arc;

use crate::db::{
    CreatePermission as DbCreatePermission, Database, PermissionRow, PermissionsFilter,
    ResourceFieldsFilter, UpdatePermission as DbUpdatePermission,
};
use crate::types::{CreatePermissionInput, UpdatePermissionInput};
use crate::validation::rules::{max_length, one_of, required_str};
use crate::validation::{ValidationErrors, Validator};
use serde_json::Value;
use uuid::Uuid;

use crate::ledger::Activity;
use crate::registry::RegistryError;
use crate::registry::audit;
use crate::registry::rules::{HTTP_ACTIONS, NAME_MAX, check_permission_shape};

/// Validate-then-persist wrapper over [`crate::db::Permissions`].
#[derive(Clone)]
pub struct Permissions {
    repo: crate::db::Permissions,
    resource_fields: crate::db::ResourceFields,
    audit: Option<Activity>,
}

impl Permissions {
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: crate::db::Permissions::new(Arc::clone(&db)),
            resource_fields: crate::db::ResourceFields::new(db),
            audit: None,
        }
    }

    /// Append ledger rows for later mutations. Reads stay silent.
    #[must_use]
    pub fn with_activity(mut self, activity: Activity) -> Self {
        self.audit = Some(activity);
        self
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn list(
        &self,
        filter: PermissionsFilter,
    ) -> Result<Vec<PermissionRow>, RegistryError> {
        Ok(self.repo.list(filter).await?)
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn get(&self, id: Uuid) -> Result<Option<PermissionRow>, RegistryError> {
        Ok(self.repo.get(id).await?)
    }

    /// Validate `input`, shape the jsonb columns, then insert.
    pub async fn create(
        &self,
        input: CreatePermissionInput,
    ) -> Result<PermissionRow, RegistryError> {
        Self::validate_create(&input)?;
        self.ensure_known_fields(
            input.resource_id,
            &input.fields,
            input.filters.as_deref(),
            input.checks.as_deref(),
        )
        .await?;

        let fields = serde_json::to_value(&input.fields)?;
        let filters = input.filters.map(Value::Array);
        let checks = input.checks.map(Value::Array);

        let row = self
            .repo
            .create(DbCreatePermission {
                resource_id: input.resource_id,
                role: input.role,
                action: input.action,
                fields,
                filters,
                checks,
            })
            .await?;
        let label = Some(format!("{} {}", row.role, row.action));
        audit::wrote(
            self.audit.as_ref(),
            "permission.created",
            "permission",
            row.id,
            label,
            audit::after(&row),
        )
        .await;
        Ok(row)
    }

    /// Validate `input`, shape the jsonb columns, then apply the patch.
    /// `None` means no row matched `id`.
    pub async fn update(
        &self,
        id: Uuid,
        input: UpdatePermissionInput,
    ) -> Result<Option<PermissionRow>, RegistryError> {
        let Some(existing) = self.repo.get(id).await? else {
            return Ok(None);
        };
        let mut v = Validator::new();
        if let Some(r) = &input.role {
            v.check("role", &r.as_str(), |s| required_str(s))
                .check("role", &r.as_str(), |s| max_length(s, NAME_MAX));
        }
        if let Some(a) = &input.action {
            v.check("action", &a.as_str(), |s| one_of(s, HTTP_ACTIONS));
        }
        if let Some(fields) = &input.fields {
            for (i, f) in fields.iter().enumerate() {
                v.check(&format!("fields[{i}]"), &f.as_str(), |s| required_str(s));
            }
        }
        v.finish()?;
        self.ensure_known_fields(
            existing.resource_id,
            input.fields.as_deref().unwrap_or(&[]),
            input.filters.as_set().map(Vec::as_slice),
            input.checks.as_set().map(Vec::as_slice),
        )
        .await?;

        let fields = input
            .fields
            .as_ref()
            .map(serde_json::to_value)
            .transpose()?;
        let filters = input.filters.map(Value::Array);
        let checks = input.checks.map(Value::Array);

        let row = self
            .repo
            .update(
                id,
                DbUpdatePermission {
                    role: input.role,
                    action: input.action,
                    fields,
                    filters,
                    checks,
                },
            )
            .await?;
        if let Some(row) = &row {
            let label = Some(format!("{} {}", row.role, row.action));
            audit::wrote(
                self.audit.as_ref(),
                "permission.updated",
                "permission",
                row.id,
                label,
                audit::after(row),
            )
            .await;
        }
        Ok(row)
    }

    /// Plain passthrough — nothing to validate about deleting by id.
    pub async fn delete(&self, id: Uuid) -> Result<bool, RegistryError> {
        let existing = if self.audit.is_some() {
            self.repo.get(id).await?
        } else {
            None
        };
        let deleted = self.repo.delete(id).await?;
        if deleted {
            if let Some(row) = existing {
                let label = Some(format!("{} {}", row.role, row.action));
                audit::wrote(
                    self.audit.as_ref(),
                    "permission.deleted",
                    "permission",
                    row.id,
                    label,
                    audit::before(&row),
                )
                .await;
            }
        }
        Ok(deleted)
    }

    /// DB-free validation entry point for `CreatePermissionInput`, used by
    /// `crates/config` without a `Database` handle. Skips the `action`
    /// `one_of` check against [`crate::registry::rules::HTTP_ACTIONS`] since config's
    /// `Action` enum allows a fifth variant, `import`, that check would
    /// reject.
    pub fn validate_shape(input: &CreatePermissionInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, input);
        check_permission_shape(
            &mut v,
            &input.fields,
            input.filters.as_deref(),
            input.checks.as_deref(),
            None,
        );
        v.finish()
    }

    /// Same as [`Self::validate_shape`], plus field names must exist on the
    /// resource (bound fields or `id`/`created_at`/`updated_at`).
    pub fn validate_shape_with_fields(
        input: &CreatePermissionInput,
        known_fields: &[&str],
    ) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, input);
        check_permission_shape(
            &mut v,
            &input.fields,
            input.filters.as_deref(),
            input.checks.as_deref(),
            Some(known_fields),
        );
        v.finish()
    }

    /// HTTP/MCP-facing validation: everything [`Self::validate_shape`]
    /// checks, plus the `action` `one_of` check against the CRUD-only
    /// allow-list.
    fn validate_create(input: &CreatePermissionInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, input);
        check_permission_shape(
            &mut v,
            &input.fields,
            input.filters.as_deref(),
            input.checks.as_deref(),
            None,
        );
        v.check("action", &input.action.as_str(), |s| {
            one_of(s, HTTP_ACTIONS)
        });
        v.finish()
    }

    async fn ensure_known_fields(
        &self,
        resource_id: Uuid,
        fields: &[String],
        filters: Option<&[Value]>,
        checks: Option<&[Value]>,
    ) -> Result<(), RegistryError> {
        let bindings = self
            .resource_fields
            .list(ResourceFieldsFilter {
                resource_id: Some(resource_id),
            })
            .await?;
        let names: Vec<&str> = bindings.iter().map(|f| f.name.as_str()).collect();
        let mut v = Validator::new();
        check_permission_shape(&mut v, fields, filters, checks, Some(&names));
        v.finish()?;
        Ok(())
    }
}

/// Role/field required-and-length checks shared by the validate entry points.
fn push_role_and_fields_errors(v: &mut Validator, input: &CreatePermissionInput) {
    v.check("role", &input.role.as_str(), |s| required_str(s))
        .check("role", &input.role.as_str(), |s| max_length(s, NAME_MAX));
    for (i, f) in input.fields.iter().enumerate() {
        v.check(&format!("fields[{i}]"), &f.as_str(), |s| required_str(s));
    }
}

#[cfg(test)]
mod tests {
    use crate::types::CreatePermissionInput;
    use uuid::Uuid;

    use super::Permissions;

    fn valid() -> CreatePermissionInput {
        CreatePermissionInput {
            resource_id: Uuid::nil(),
            role: "editor".to_owned(),
            action: "create".to_owned(),
            fields: vec!["title".to_owned()],
            filters: None,
            checks: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_input() {
        assert!(Permissions::validate_shape(&valid()).is_ok());
    }

    #[test]
    fn rejects_blank_role() {
        let input = CreatePermissionInput {
            role: "   ".to_owned(),
            ..valid()
        };
        let err = Permissions::validate_shape(&input).expect_err("blank role is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "role" && e.code == "required"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_over_length_role() {
        let input = CreatePermissionInput {
            role: "a".repeat(64),
            ..valid()
        };
        let err = Permissions::validate_shape(&input).expect_err("64 chars exceeds NAME_MAX");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "role" && e.code == "max_length"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn role_has_no_identifier_check() {
        // Unlike `name`, `role` is free text — hyphens/spaces are fine.
        let input = CreatePermissionInput {
            role: "content editor-lead".to_owned(),
            ..valid()
        };
        assert!(Permissions::validate_shape(&input).is_ok());
    }

    #[test]
    fn rejects_blank_field_entry() {
        let input = CreatePermissionInput {
            fields: vec!["title".to_owned(), "  ".to_owned()],
            ..valid()
        };
        let err = Permissions::validate_shape(&input).expect_err("blank field entry is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "fields[1]" && e.code == "required"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn validate_shape_skips_the_action_one_of_check() {
        let input = CreatePermissionInput {
            action: "import".to_owned(),
            ..valid()
        };
        assert!(Permissions::validate_shape(&input).is_ok());
    }

    #[test]
    fn validate_create_rejects_invalid_action() {
        let input = CreatePermissionInput {
            action: "frobnicate".to_owned(),
            ..valid()
        };
        let err =
            Permissions::validate_create(&input).expect_err("out-of-vocabulary action is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "action" && e.code == "invalid_value"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn validate_create_rejects_import_action() {
        // `import` is valid in config's `Action` enum but not in the
        // metadata endpoint's HTTP_ACTIONS allow-list.
        let input = CreatePermissionInput {
            action: "import".to_owned(),
            ..valid()
        };
        let err = Permissions::validate_create(&input)
            .expect_err("import is not in HTTP_ACTIONS, so validate_create must reject it");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "action" && e.code == "invalid_value"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn validate_shape_with_fields_rejects_unbound_names() {
        let err = Permissions::validate_shape_with_fields(&valid(), &["body"])
            .expect_err("title is not bound");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "fields[0]" && e.code == "unknown_field"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn validate_shape_with_fields_accepts_row_columns_without_bindings() {
        let input = CreatePermissionInput {
            fields: vec![
                "id".to_owned(),
                "created_at".to_owned(),
                "updated_at".to_owned(),
            ],
            ..valid()
        };
        assert!(Permissions::validate_shape_with_fields(&input, &[]).is_ok());
    }
}
