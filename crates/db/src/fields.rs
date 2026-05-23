use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

#[allow(clippy::struct_excessive_bools)] // mirrors the `sn_fields` table columns 1:1
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct FieldRow {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub name: String,
    pub field_type: String,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub is_unique: bool,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateField {
    pub resource_id: Uuid,
    pub name: String,
    pub field_type: String,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
}

/// Outer `Some` = "the caller is updating this column"; inner `Option` carries
/// the value (with `None` = SQL NULL). Plain `Option<T>` is used where there
/// is no meaningful NULL state.
#[allow(clippy::option_option)] // documented 3-state update encoding (see struct doc)
#[derive(Debug, Clone, Default)]
pub struct UpdateField {
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub is_unique: Option<bool>,
    pub display_name: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub content_type: Option<Option<String>>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Option<Value>>,
    pub relations: Option<Option<Value>>,
}

#[derive(Debug, Clone, Default)]
pub struct FieldsFilter {
    pub resource_id: Option<Uuid>,
}

const COLUMNS: &str = "id, resource_id, name, field_type, required, sortable, searchable, \
     is_unique, display_name, description, content_type, default_value, \
     enum_values, validations, generated_from, relations, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct Fields {
    pool: PgPool,
}

impl Fields {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn list(&self, filter: FieldsFilter) -> Result<Vec<FieldRow>> {
        let rows = if let Some(rid) = filter.resource_id {
            let sql =
                format!("SELECT {COLUMNS} FROM sn_fields WHERE resource_id = $1 ORDER BY name");
            sqlx::query_as::<_, FieldRow>(AssertSqlSafe(sql))
                .bind(rid)
                .fetch_all(&self.pool)
                .await?
        } else {
            let sql = format!("SELECT {COLUMNS} FROM sn_fields ORDER BY resource_id, name");
            sqlx::query_as::<_, FieldRow>(AssertSqlSafe(sql))
                .fetch_all(&self.pool)
                .await?
        };
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<FieldRow>> {
        let sql = format!("SELECT {COLUMNS} FROM sn_fields WHERE id = $1");
        let row = sqlx::query_as::<_, FieldRow>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreateField) -> Result<FieldRow> {
        let sql = format!(
            "INSERT INTO sn_fields
                (resource_id, name, field_type, required, sortable, searchable, is_unique,
                 display_name, description, content_type, default_value, enum_values,
                 validations, generated_from, relations)
             VALUES ($1, $2, $3, COALESCE($4, false), COALESCE($5, false), COALESCE($6, false),
                     COALESCE($7, false), $8, $9, $10, $11, $12, $13, $14, $15)
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, FieldRow>(AssertSqlSafe(sql))
            .bind(input.resource_id)
            .bind(&input.name)
            .bind(&input.field_type)
            .bind(input.required)
            .bind(input.sortable)
            .bind(input.searchable)
            .bind(input.is_unique)
            .bind(&input.display_name)
            .bind(&input.description)
            .bind(&input.content_type)
            .bind(&input.default_value)
            .bind(&input.enum_values)
            .bind(&input.validations)
            .bind(&input.generated_from)
            .bind(&input.relations)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdateField) -> Result<Option<FieldRow>> {
        let display_name_set = input.display_name.is_some();
        let display_name_value = input.display_name.unwrap_or(None);
        let description_set = input.description.is_some();
        let description_value = input.description.unwrap_or(None);
        let content_type_set = input.content_type.is_some();
        let content_type_value = input.content_type.unwrap_or(None);
        let generated_from_set = input.generated_from.is_some();
        let generated_from_value = input.generated_from.unwrap_or(None);
        let relations_set = input.relations.is_some();
        let relations_value = input.relations.unwrap_or(None);

        let sql = format!(
            "UPDATE sn_fields SET
                field_type     = COALESCE($2, field_type),
                required       = COALESCE($3, required),
                sortable       = COALESCE($4, sortable),
                searchable     = COALESCE($5, searchable),
                is_unique      = COALESCE($6, is_unique),
                display_name   = CASE WHEN $7 THEN $8 ELSE display_name END,
                description    = CASE WHEN $9 THEN $10 ELSE description END,
                content_type   = CASE WHEN $11 THEN $12 ELSE content_type END,
                default_value  = COALESCE($13, default_value),
                enum_values    = COALESCE($14, enum_values),
                validations    = COALESCE($15, validations),
                generated_from = CASE WHEN $16 THEN $17 ELSE generated_from END,
                relations      = CASE WHEN $18 THEN $19 ELSE relations END,
                updated_at     = now()
             WHERE id = $1
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, FieldRow>(AssertSqlSafe(sql))
            .bind(id)
            .bind(&input.field_type)
            .bind(input.required)
            .bind(input.sortable)
            .bind(input.searchable)
            .bind(input.is_unique)
            .bind(display_name_set)
            .bind(display_name_value)
            .bind(description_set)
            .bind(description_value)
            .bind(content_type_set)
            .bind(content_type_value)
            .bind(&input.default_value)
            .bind(&input.enum_values)
            .bind(&input.validations)
            .bind(generated_from_set)
            .bind(generated_from_value)
            .bind(relations_set)
            .bind(relations_value)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM sn_fields WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
