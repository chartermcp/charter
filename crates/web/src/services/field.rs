//! `FieldService` — CRUD over the `fields` registry table, composing the
//! `db::Fields` repository + the `Ledger` for audit.
//!
//! Mirrors [`RegistryResourceService`](crate::services::registry_resource): the
//! repository calls, the `CreateField`/`UpdateField` construction (including the
//! `enum_values`/`validations` jsonb translation), and the `audit::record`
//! writes live here; the handlers stay thin and only format the JSON:API
//! response. `fields` is a child of `resources`, so each row carries a
//! `resource` relationship.

use std::sync::Arc;

use db::{CreateField, Database, FieldRow, Fields, FieldsFilter, UpdateField};
use ledger::{Actor, Ledger};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::inputs::{CreateFieldInput, UpdateFieldInput};
use crate::http::jsonapi::{AsResource, Resource, one_relationship};
use crate::services::audit;

/// JSON:API `type` for field objects.
pub(crate) const TYPE_NAME: &str = "fields";

/// JSON:API `type` of the parent resource (used in the `resource` relationship).
const RESOURCE_TYPE: &str = "resources";

impl AsResource for FieldRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            attributes: json!({
                "name": self.name,
                "type": self.field_type,
                "required": self.required,
                "sortable": self.sortable,
                "searchable": self.searchable,
                "unique": self.is_unique,
                "display_name": self.display_name,
                "description": self.description,
                "content_type": self.content_type,
                "default_value": self.default_value,
                "enum_values": self.enum_values,
                "validations": self.validations,
                "generated_from": self.generated_from,
                "relations": self.relations,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: Some(one_relationship(
                "resource",
                RESOURCE_TYPE,
                self.resource_id,
            )),
        }
    }
}

#[derive(Clone)]
pub(crate) struct FieldService {
    pub(crate) db: Arc<dyn Database>,
    pub(crate) ledger: Arc<dyn Ledger>,
}

impl FieldService {
    pub(crate) fn new(db: Arc<dyn Database>, ledger: Arc<dyn Ledger>) -> Self {
        Self { db, ledger }
    }

    fn repo(&self) -> Fields {
        Fields::new(Arc::clone(&self.db))
    }

    /// List fields, optionally scoped to a single resource.
    pub(crate) async fn list(&self, filter: FieldsFilter) -> Result<Vec<FieldRow>, ApiError> {
        Ok(self.repo().list(filter).await?)
    }

    /// Fetch a single field by id, or `NotFound`.
    pub(crate) async fn get(&self, id: Uuid) -> Result<FieldRow, ApiError> {
        self.repo().get(id).await?.ok_or(ApiError::NotFound)
    }

    /// Create a field from a validated input, then record a `field.created`
    /// audit entry.
    pub(crate) async fn create(
        &self,
        input: CreateFieldInput,
        actor: Option<Actor>,
    ) -> Result<FieldRow, ApiError> {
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
        audit::record(
            &self.ledger,
            actor,
            "field.created",
            audit::object("field", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Apply a partial update from a validated input, then record a
    /// `field.updated` audit entry. Returns `NotFound` when the row does not
    /// exist.
    pub(crate) async fn update(
        &self,
        id: Uuid,
        input: UpdateFieldInput,
        actor: Option<Actor>,
    ) -> Result<FieldRow, ApiError> {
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
            .ok_or(ApiError::NotFound)?;
        audit::record(
            &self.ledger,
            actor,
            "field.updated",
            audit::object("field", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Delete a field, recording a `field.deleted` audit entry. Returns
    /// `NotFound` when no row was removed.
    pub(crate) async fn delete(&self, id: Uuid, actor: Option<Actor>) -> Result<(), ApiError> {
        if self.repo().delete(id).await? {
            audit::record(
                &self.ledger,
                actor,
                "field.deleted",
                audit::object("field", id),
                None,
            )
            .await;
            Ok(())
        } else {
            Err(ApiError::NotFound)
        }
    }
}
