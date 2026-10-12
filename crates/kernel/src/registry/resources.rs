//! `Resources` — validate-then-persist wrapper over [`crate::db::Resources`].

use std::sync::Arc;

use crate::db::{
    CreateResource as DbCreateResource, Database, ResourceRow, UpdateResource as DbUpdateResource,
};
use crate::types::{CreateResourceInput, UpdateResourceInput};
use crate::validation::rules::{identifier, lowercase, max_length, required_str};
use crate::validation::{ValidationErrors, Validator};
use uuid::Uuid;

use crate::ledger::Activity;
use crate::registry::RegistryError;
use crate::registry::audit;
use crate::registry::rules::{LONG_TEXT_MAX, NAME_MAX, not_reserved_table_prefix};

/// Validate-then-persist wrapper over [`crate::db::Resources`].
#[derive(Clone)]
pub struct Resources {
    repo: crate::db::Resources,
    fields: crate::db::Fields,
    audit: Option<Activity>,
}

impl Resources {
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self {
            repo: crate::db::Resources::new(Arc::clone(&db)),
            fields: crate::db::Fields::new(db),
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

        // Advisory, not authoritative: this and the INSERT are separate
        // round-trips, so a race can still hit the real `UNIQUE(name)`
        // constraint — that's fine, Postgres remains the source of truth.
        // This just gives the common case a clean, immediate 409. The
        // synthesized error mimics Postgres' real unique-violation shape
        // (`resources_name_key` / `Key (name)=(...) already exists.`) so
        // `map_database_error` renders an identical 409 either way.
        if self.repo.exists_by_name(&input.name).await? {
            return Err(RegistryError::Database(crate::db::Error::UniqueViolation {
                constraint: Some("metadata_resources_name_key".to_owned()),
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
        audit::wrote(
            self.audit.as_ref(),
            "resource.created",
            "resource",
            row.id,
            Some(row.name.clone()),
            audit::after(&row),
        )
        .await;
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
        if let Some(d) = input.description.as_set() {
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
        if let Some(row) = &row {
            audit::wrote(
                self.audit.as_ref(),
                "resource.updated",
                "resource",
                row.id,
                Some(row.name.clone()),
                audit::after(row),
            )
            .await;
        }
        Ok(row)
    }

    /// Refuse to drop a resource that other relation fields still point at.
    /// Irreversible: `crate::db::Resources::delete` also drops the resource's
    /// physical data table, so its rows are gone too, not just the metadata.
    pub async fn delete(&self, id: Uuid) -> Result<bool, RegistryError> {
        let Some(existing) = self.repo.get(id).await? else {
            return Ok(false);
        };
        let inbound = self.fields.targeting_resource(&existing.name).await?;
        if !inbound.is_empty() {
            let names: Vec<&str> = inbound.iter().map(|f| f.name.as_str()).collect();
            return Err(RegistryError::Validation(ValidationErrors {
                errors: vec![crate::validation::FieldError {
                    field: "id".to_owned(),
                    code: "referenced",
                    message: format!(
                        "cannot delete resource `{}`; relation field(s) still target it: {}",
                        existing.name,
                        names.join(", ")
                    ),
                }],
            }));
        }
        let deleted = self.repo.delete(id).await?;
        if deleted {
            audit::wrote(
                self.audit.as_ref(),
                "resource.deleted",
                "resource",
                existing.id,
                Some(existing.name.clone()),
                audit::before(&existing),
            )
            .await;
        }
        Ok(deleted)
    }

    /// DB-free validation entry point for `CreateResourceInput`, used by
    /// `crates/config` without a `Database` handle or the name-conflict
    /// pre-flight (its own upsert already handles that).
    pub fn validate_shape(input: &CreateResourceInput) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &input.name.as_str(), |s| required_str(s))
            .check("name", &input.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("name", &input.name.as_str(), |s| identifier(s))
            .check("name", &input.name.as_str(), |s| lowercase(s))
            .check("name", &input.name.as_str(), |s| {
                not_reserved_table_prefix(s)
            });
        if let Some(d) = &input.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        v.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::types::CreateResourceInput;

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

    /// Two names differing only in case would map to one physical table.
    #[test]
    fn rejects_an_uppercase_name() {
        let input = CreateResourceInput {
            name: "Posts".to_owned(),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("uppercase shares a table");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "not_lowercase"),
            "{:?}",
            err.errors
        );
    }

    /// A `metadata_`-prefixed name would mount onto one of Charter's own tables.
    #[test]
    fn rejects_a_metadata_prefixed_name() {
        let input = CreateResourceInput {
            name: "metadata_users".to_owned(),
            ..valid()
        };
        let err = Resources::validate_shape(&input).expect_err("reserved prefix");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "name" && e.code == "reserved_prefix"),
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

    #[tokio::test]
    async fn create_with_activity_appends_one_ledger_row() {
        let sqlite = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let pool = crate::Pool::Sqlite(sqlite);
        crate::db::migrate(&pool).await.unwrap();
        let db = crate::db::database_for_pool(&pool, otel::noop());
        let ledger = crate::ledger::ledger_for_pool(&pool, otel::noop());
        let activity = crate::ledger::Activity::new(
            std::sync::Arc::clone(&ledger),
            crate::ledger::Entity {
                kind: "cli".to_owned(),
                id: "resources create".to_owned(),
                label: None,
            },
            "cli",
        );

        let created = Resources::new(std::sync::Arc::clone(&db))
            .with_activity(activity)
            .create(valid())
            .await
            .unwrap();

        let rows = ledger
            .list(&crate::ledger::LedgerFilter::default(), 10, 0)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "resource.created");
        assert_eq!(
            rows[0].object.as_ref().unwrap()["id"],
            created.id.to_string()
        );
        assert_eq!(rows[0].subject.as_ref().unwrap()["id"], "resources create");
        assert_eq!(rows[0].context["source"], "cli");

        Resources::new(db)
            .create(CreateResourceInput {
                name: "comments".to_owned(),
                ..valid()
            })
            .await
            .unwrap();
        let rows = ledger
            .list(&crate::ledger::LedgerFilter::default(), 10, 0)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "a registry without activity does not append");
    }
}
