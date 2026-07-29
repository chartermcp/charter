//! `Resources` — validate-then-persist wrapper over [`db::Resources`].

use std::sync::Arc;

use db::{
    CreateResource as DbCreateResource, Database, ResourceRow, UpdateResource as DbUpdateResource,
};
use types::{CreateResourceInput, UpdateResourceInput};
use uuid::Uuid;
use validation::rules::{identifier, max_length, required_str};
use validation::{ValidationErrors, Validator};

use crate::RegistryError;
use crate::rules::{LONG_TEXT_MAX, NAME_MAX};

/// Validate-then-persist wrapper over [`db::Resources`].
///
/// Mirrors `db::Resources`'s naming and `::new(db: Arc<dyn Database>)`
/// constructor shape, so a call site migrating from `db::Resources` to this
/// type only needs to change a `use`.
#[derive(Clone)]
pub struct Resources {
    repo: db::Resources,
}

impl Resources {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: db::Resources::new(db),
        }
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn list(&self) -> Result<Vec<ResourceRow>, RegistryError> {
        Ok(self.repo.list().await?)
    }

    /// Plain passthrough — no validation applies to a read.
    pub async fn get(&self, id: Uuid) -> Result<Option<ResourceRow>, RegistryError> {
        Ok(self.repo.get(id).await?)
    }

    /// Validate `input`, pre-flight check for a name conflict, then insert.
    pub async fn create(&self, input: CreateResourceInput) -> Result<ResourceRow, RegistryError> {
        Self::validate_shape(&input)?;

        // Advisory, not authoritative: `exists_by_name` and the INSERT below
        // are two separate round-trips, so under a race two callers can both
        // pass this check and then one still hits the real `UNIQUE(name)`
        // constraint on `resources` — which is fine and deliberate, Postgres
        // is still the source of truth for uniqueness. This check exists so
        // the common (non-racing) case gets a clean, immediate 409 instead of
        // waiting on a round-trip to the INSERT to find out.
        //
        // The synthesized error below is shaped to match what Postgres
        // itself emits on that constraint: `resources_name_key` is Postgres'
        // default constraint name for `name text UNIQUE` on `resources` (see
        // `crates/db/src/schema.rs`), and the `detail` string mimics the
        // `Key (name)=(...) already exists.` line Postgres attaches to a
        // real unique-violation error. That keeps `map_database_error` in
        // the server crate — which parses that exact `DETAIL` shape — able
        // to render an identical 409 either way, so
        // `resources_duplicate_name_is_409_conflict` stays green whichever
        // path produced the error.
        if self.repo.exists_by_name(&input.name).await? {
            return Err(RegistryError::Database(db::Error::UniqueViolation {
                constraint: Some("resources_name_key".to_owned()),
                detail: Some(format!("Key (name)=({}) already exists.", input.name)),
            }));
        }

        let row = self
            .repo
            .create(DbCreateResource {
                name: input.name,
                description: input.description,
                enabled: input.enabled,
                read_only: input.read_only,
                allow_anonymous_access: input.allow_anonymous_access,
            })
            .await?;
        Ok(row)
    }

    /// Validate `input`, then apply the patch. `None` means no row matched
    /// `id`.
    pub async fn update(
        &self,
        id: Uuid,
        input: UpdateResourceInput,
    ) -> Result<Option<ResourceRow>, RegistryError> {
        let mut v = Validator::new();
        if let Some(Some(d)) = &input.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        v.finish()?;

        let row = self
            .repo
            .update(
                id,
                DbUpdateResource {
                    description: input.description,
                    enabled: input.enabled,
                    read_only: input.read_only,
                    allow_anonymous_access: input.allow_anonymous_access,
                },
            )
            .await?;
        Ok(row)
    }

    /// Plain passthrough — nothing to validate about deleting by id.
    pub async fn delete(&self, id: Uuid) -> Result<bool, RegistryError> {
        Ok(self.repo.delete(id).await?)
    }

    /// DB-free validation entry point for `CreateResourceInput`.
    ///
    /// Lets `crates/config` validate a resource before running its own
    /// upsert SQL, without needing a `Database` handle or going through
    /// `create`'s pre-flight name-conflict lookup (config's own upsert
    /// already handles "does this name exist"). `create` calls this rather
    /// than duplicating the rule list, so the HTTP path and the config path
    /// can never drift.
    pub fn validate_shape(input: &CreateResourceInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &input.name.as_str(), |s| required_str(s))
            .check("name", &input.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("name", &input.name.as_str(), |s| identifier(s));
        if let Some(d) = &input.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        v.finish()
    }
}

#[cfg(test)]
mod tests {
    use types::CreateResourceInput;

    use super::Resources;

    fn valid() -> CreateResourceInput {
        CreateResourceInput {
            name: "posts".to_owned(),
            description: None,
            enabled: None,
            read_only: None,
            allow_anonymous_access: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_input() {
        assert!(Resources::validate_shape(&valid()).is_ok());
    }

    #[test]
    fn rejects_blank_name() {
        let input = CreateResourceInput {
            name: "   ".to_owned(),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("blank name is invalid");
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
        let input = CreateResourceInput {
            name: "a".repeat(64),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("64 chars exceeds NAME_MAX");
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
        let input = CreateResourceInput {
            name: "posts-table".to_owned(),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("hyphen is not identifier-safe");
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
        let input = CreateResourceInput {
            description: Some("a".repeat(4097)),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("4097 chars exceeds LONG_TEXT_MAX");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "description" && e.code == "max_length"),
            "{:?}",
            err.errors
        );
    }
}
