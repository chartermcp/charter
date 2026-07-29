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
///
/// Mirrors `db::Permissions`'s naming and `::new(db: Arc<dyn Database>)`
/// constructor shape, so a call site migrating from `db::Permissions` to
/// this type only needs to change a `use`.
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
    /// `None` means no row matched `id`.
    ///
    /// Unlike `Fields::update`, this needs no read: a permission's
    /// `role`/`action`/`fields` checks are independent of one another and of
    /// any existing row state, so there's no "effective value" to resolve
    /// first.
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

    /// DB-free validation entry point for `CreatePermissionInput`.
    ///
    /// Lets `crates/config` validate a permission before running its own
    /// upsert SQL, without a `Database` handle. Skips the `action` `one_of`
    /// check that [`Self::validate_create`] applies (against
    /// [`crate::rules::HTTP_ACTIONS`], the four CRUD verbs): config's
    /// `config::types::Action` enum has a fifth variant, `import`, which the
    /// HTTP/MCP allow-list would incorrectly reject. See the doc on
    /// [`crate::rules::HTTP_ACTIONS`] for the full rationale.
    pub fn validate_shape(input: &CreatePermissionInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        push_role_and_fields_errors(&mut v, &input.role, &input.fields);
        v.finish()
    }

    /// The HTTP/MCP-facing validation `create` uses: everything
    /// [`Self::validate_shape`] checks, plus the `action` `one_of` check
    /// against the narrower CRUD-only allow-list those two callers enforce.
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
        // `import` is rejected by `Permissions::create`'s internal
        // `validate_create` (via HTTP_ACTIONS) but accepted by
        // `validate_shape`, since config's own `Action` enum allows it.
        let input = CreatePermissionInput {
            action: "import".to_owned(),
            ..valid()
        };
        assert!(Permissions::validate_shape(&input).is_ok());
    }
}
