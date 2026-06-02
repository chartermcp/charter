//! Wire-level input types for the field POST/PATCH endpoints.
//!
//! `CreateFieldInput` uses `Option<bool>` so missing keys fall back to the
//! column default at write time; `UpdateFieldInput` uses `Option<T>` so only
//! the keys present in the body are applied. Unknown JSON keys are dropped by
//! the [`Valid`](validation::Valid) extractor before we ever see the struct.

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;
use validation::rules::{identifier, max_length, one_of, required_str};
use validation::{Validate, ValidationErrors, Validator};

const NAME_MAX: usize = 63; // matches Postgres identifier limit
const SHORT_TEXT_MAX: usize = 255;
const LONG_TEXT_MAX: usize = 4096;

const FIELD_TYPES: &[&str] = &[
    "string",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "json",
    "uuid",
    "text",
    "enum",
    "relation",
];

#[derive(Debug, Deserialize)]
pub(crate) struct CreateFieldInput {
    pub resource_id: Uuid,
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
}

impl Validate for CreateFieldInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.as_str(), |s| required_str(s))
            .check("name", &self.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("name", &self.name.as_str(), |s| identifier(s))
            .check("type", &self.field_type.as_str(), |s| {
                one_of(s, FIELD_TYPES)
            });

        if self.field_type == "enum" {
            match &self.enum_values {
                Some(vals) if !vals.is_empty() => {
                    for (i, value) in vals.iter().enumerate() {
                        v.check(&format!("enum_values[{i}]"), &value.as_str(), |s| {
                            required_str(s)
                        });
                    }
                }
                _ => v.push(
                    "enum_values",
                    "required",
                    "must contain at least one value when type is `enum`",
                ),
            }
        }

        if self.field_type == "relation" {
            match self.relations.as_ref().and_then(Value::as_object) {
                Some(obj) => {
                    if obj.get("resource").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.resource",
                            "required",
                            "relations.resource is required for relation fields",
                        );
                    }
                    if obj.get("field").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.field",
                            "required",
                            "relations.field is required for relation fields",
                        );
                    }
                    if obj.get("type").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.type",
                            "required",
                            "relations.type is required for relation fields",
                        );
                    }
                }
                _ => v.push(
                    "relations",
                    "required",
                    "relations object is required when type is `relation`",
                ),
            }
        }

        if let Some(d) = &self.display_name {
            v.check("display_name", &d.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        if let Some(d) = &self.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        if let Some(ct) = &self.content_type {
            v.check("content_type", &ct.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        v.finish()
    }
}

#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Deserialize)]
pub(crate) struct UpdateFieldInput {
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub display_name: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub content_type: Option<Option<String>>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    pub generated_from: Option<Option<Value>>,
    pub relations: Option<Option<Value>>,
}

impl Validate for UpdateFieldInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(t) = &self.field_type {
            v.check("type", &t.as_str(), |s| one_of(s, FIELD_TYPES));
        }
        v.finish()
    }
}
