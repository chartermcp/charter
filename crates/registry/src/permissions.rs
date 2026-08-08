//! `Permissions` — validate-then-persist wrapper over [`db::Permissions`].

use std::sync::Arc;

use db::{
    CreatePermission as DbCreatePermission, Database, PermissionRow, PermissionsFilter,
    UpdatePermission as DbUpdatePermission,
};
use serde_json::Value;
use types::{CreatePermissionInput, UpdatePermissionInput};
use uuid::Uuid;
use validation::rules::{max_length, one_of, required_str};
use validation::{ValidationErrors, Validator};

use crate::RegistryError;
use crate::rules::{HTTP_ACTIONS, NAME_MAX};

/// Validate-then-persist wrapper over [`db::Permissions`].
#[derive(Clone)]
pub struct Permissions {
    repo: db::Permissions,
}

impl Permissions {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: db::Permissions::new(db),
        }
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
        Ok(row)
    }

    /// Validate `input`, shape the jsonb columns, then apply the patch.
    /// `None` means no row matched `id`. Unlike `Fields::update`, this needs
    /// no read — checks are independent of any existing row state.
    pub async fn update(
        &self,
        id: Uuid,
        input: UpdatePermissionInput,
    ) -> Result<Option<PermissionRow>, RegistryError> {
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

        let fields = input
            .fields
            .as_ref()
            .map(serde_json::to_value)
            .transpose()?;
        let filters = input.filters.map(|opt| opt.map(Value::Array));
        let checks = input.checks.map(|opt| opt.map(Value::Array));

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
        Ok(row)
    }

    /// Plain passthrough — nothing to validate about deleting by id.
    pub async fn delete(&self, id: Uuid) -> Result<bool, RegistryError> {
        Ok(self.repo.delete(id).await?)
    }

    /// DB-free validation entry point for `CreatePermissionInput`, used by
    /// `crates/config` without a `Database` handle. Skips the `action`
    /// `one_of` check against [`crate::rules::HTTP_ACTIONS`] since config's
    /// `Action` enum allows a fifth variant, `import`, that check would
    /// reject.
    pub fn validate_shape(input: &CreatePermissionInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, &input.role, &input.fields);
        v.finish()
    }

    /// HTTP/MCP-facing validation: everything [`Self::validate_shape`]
    /// checks, plus the `action` `one_of` check against the CRUD-only
    /// allow-list.
    fn validate_create(input: &CreatePermissionInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, &input.role, &input.fields);
        v.check("action", &input.action.as_str(), |s| {
            one_of(s, HTTP_ACTIONS)
        });
        v.finish()
    }
}

/// Rule list shared by [`Permissions::validate_shape`] and
/// [`Permissions::validate_create`], factored out so the two never drift
/// apart.
fn push_role_and_fields_errors(v: &mut Validator, role: &str, fields: &[String]) {
    v.check("role", &role, |s| required_str(s))
        .check("role", &role, |s| max_length(s, NAME_MAX));
    for (i, f) in fields.iter().enumerate() {
        v.check(&format!("fields[{i}]"), &f.as_str(), |s| required_str(s));
    }
}

#[cfg(test)]
mod tests {
    use types::CreatePermissionInput;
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
}
