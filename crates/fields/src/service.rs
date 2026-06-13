//! `FieldService` — the use-case layer for `/fields`, composing the
//! [`db::Fields`] repository with the [`ledger::Ledger`] audit port.
//!
//! The handlers stay thin (parse input, format the JSON:API response); this
//! service owns the work between them and storage: translating validated inputs
//! into the repository's `CreateField`/`UpdateField` shapes, mapping a missing
//! row to [`Error::NotFound`], and writing the best-effort audit entry. Both
//! dependencies are injected as ports (`Arc<dyn Database>`, `Arc<dyn Ledger>`),
//! so the service is backend-agnostic and easy to fake in tests.

use std::sync::Arc;

use db::{CreateField, Database, FieldRow, Fields, FieldsFilter, UpdateField};
use ledger::{Actor, AppendRecord, Entity, Ledger};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::Error;
use crate::inputs::{CreateFieldInput, UpdateFieldInput};

/// CRUD use cases for fields. Cheap to clone — holds two `Arc` ports.
#[derive(Clone)]
pub struct FieldService {
    db: Arc<dyn Database>,
    ledger: Arc<dyn Ledger>,
}

impl FieldService {
    pub const fn new(db: Arc<dyn Database>, ledger: Arc<dyn Ledger>) -> Self {
        Self { db, ledger }
    }

    /// The data-access repository over the [`db::Database`] port.
    fn repo(&self) -> Fields {
        Fields::new(Arc::clone(&self.db))
    }

    /// List fields, optionally scoped to a single resource.
    pub(crate) async fn list(&self, filter: FieldsFilter) -> Result<Vec<FieldRow>, Error> {
        Ok(self.repo().list(filter).await?)
    }

    /// Fetch a single field by id, or [`Error::NotFound`].
    pub(crate) async fn get(&self, id: Uuid) -> Result<FieldRow, Error> {
        self.repo().get(id).await?.ok_or(Error::NotFound)
    }

    /// Create a field from a validated input, then record a `field.created`
    /// audit entry.
    pub(crate) async fn create(
        &self,
        input: CreateFieldInput,
        actor: Option<Actor>,
    ) -> Result<FieldRow, Error> {
        let enum_values = match input.enum_values {
            Some(v) => Some(serde_json::to_value(v)?),
            None => None,
        };
        let validations = input.validations.map(Value::Array);

        let row = self
            .repo()
            .create(CreateField {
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
        self.audit(
            actor,
            "field.created",
            row.id.to_string(),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Apply a partial update from a validated input, then record a
    /// `field.updated` audit entry. Returns [`Error::NotFound`] when the row
    /// does not exist.
    pub(crate) async fn update(
        &self,
        id: Uuid,
        input: UpdateFieldInput,
        actor: Option<Actor>,
    ) -> Result<FieldRow, Error> {
        let enum_values = match input.enum_values {
            Some(v) => Some(serde_json::to_value(v)?),
            None => None,
        };
        let validations = input.validations.map(Value::Array);

        let row = self
            .repo()
            .update(
                id,
                UpdateField {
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
            .await?
            .ok_or(Error::NotFound)?;
        self.audit(
            actor,
            "field.updated",
            row.id.to_string(),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Delete a field, recording a `field.deleted` audit entry. Returns
    /// [`Error::NotFound`] when no row was removed.
    pub(crate) async fn delete(&self, id: Uuid, actor: Option<Actor>) -> Result<(), Error> {
        if self.repo().delete(id).await? {
            self.audit(actor, "field.deleted", id.to_string(), None)
                .await;
            Ok(())
        } else {
            Err(Error::NotFound)
        }
    }

    /// Append a best-effort audit entry for a field mutation. The subject is the
    /// admin resolved by the parent router and stashed as a [`ledger::Actor`]
    /// request extension. Ledger failures are logged and swallowed — auditing
    /// must never turn a successful write into an error.
    async fn audit(&self, actor: Option<Actor>, action: &str, id: String, after: Option<Value>) {
        let result = self
            .ledger
            .append(AppendRecord {
                action: action.to_owned(),
                subject: actor.map(|a| a.0),
                object: Some(Entity {
                    kind: "field".to_owned(),
                    id,
                    label: None,
                }),
                data: after.map(|v| json!({ "after": v })),
                ..Default::default()
            })
            .await;
        if let Err(err) = result {
            tracing::warn!(error = %err, action, "ledger append failed");
        }
    }
}
