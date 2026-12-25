use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::Value;

use crate::actions::fields::{self, Binding, FieldInput};
use crate::http::handlers::console::resources::find_resource_or_404;
use crate::models::Field;

#[laravel::input]
#[validate(authenticated)]
pub struct AttachFieldInput {
    #[validate(required)]
    pub field_name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub sortable: bool,
    #[serde(default)]
    pub searchable: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub validations_json: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub position: Option<i32>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateBindingInput {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub sortable: bool,
    #[serde(default)]
    pub searchable: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub validations_json: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub position: Option<i32>,
}

#[laravel::input]
pub struct LayoutFieldItem {
    #[validate(required)]
    pub field_name: String,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub position: Option<i32>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ReorderFieldsInput {
    #[serde(default)]
    pub fields: Vec<LayoutFieldItem>,
}

pub async fn store(Params(name): Params<String>, Valid(input): Valid<AttachFieldInput>) -> laravel::Result<Redirect> {
    let resource = find_resource_or_404(&name).await?;
    let Some(field) = Field::query()
        .filter(Field::deleted_at.is_null() & Field::name.eq(input.field_name.as_str()))
        .first()
        .await?
    else {
        invalid!(field_name => format!("Field `{}` was not found.", input.field_name));
    };

    let binding = build_binding(BindingDraft {
        field_type: &field.field_type,
        required: input.required,
        sortable: input.sortable,
        searchable: input.searchable,
        unique: input.unique,
        raw_default: input.default_value.as_deref(),
        raw_validations: input.validations_json.as_deref(),
        generated_from: None,
        section: input.section,
        position: input.position,
    })?;

    if let Err(error) = fields::attach(&field, &resource, binding).await {
        invalid!(field_name => error.to_string());
    }

    inertia::flash("toast", format!("Attached `{}` to `{}`.", field.name, resource.name))?;

    Ok(Redirect::to(format!("/console/resources/{}", resource.name)))
}

pub async fn update(
    Params((name, field_name)): Params<(String, String)>,
    Valid(input): Valid<UpdateBindingInput>,
) -> laravel::Result<Redirect> {
    let resource = find_resource_or_404(&name).await?;
    let mut field = Field::query()
        .filter(Field::deleted_at.is_null() & Field::name.eq(field_name.as_str()))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    let existing_generated_from = resource
        .fields()
        .joined()
        .find(field.id)
        .await?
        .and_then(|bound| bound.join.generated_from);

    let next_display_name = input
        .display_name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let next_description = input
        .description
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let next_enum_values = if field.field_type == "enum" {
        input.enum_values.map(|values| {
            Value::Array(
                values
                    .into_iter()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .map(Value::String)
                    .collect(),
            )
        })
    } else {
        field.enum_values.clone()
    };

    let shared_changed = next_display_name != field.display_name
        || next_description != field.description
        || (field.field_type == "enum" && next_enum_values.is_some() && next_enum_values != field.enum_values);

    if shared_changed {
        field = match fields::update(
            field.id,
            FieldInput {
                name: field.name.clone(),
                content_type: field.content_type.clone().or_else(|| Some(field.field_type.clone())),
                display_name: next_display_name,
                description: next_description,
                enum_values: if field.field_type == "enum" {
                    next_enum_values.or_else(|| field.enum_values.clone())
                } else {
                    None
                },
                relations: field.relations.clone(),
                sensitive: field.sensitive,
            },
        )
        .await
        {
            Ok(updated) => updated,
            Err(error) => invalid!(display_name => error.to_string()),
        };
    }

    let binding = build_binding(BindingDraft {
        field_type: &field.field_type,
        required: input.required,
        sortable: input.sortable,
        searchable: input.searchable,
        unique: input.unique,
        raw_default: input.default_value.as_deref(),
        raw_validations: input.validations_json.as_deref(),
        generated_from: existing_generated_from,
        section: input.section,
        position: input.position,
    })?;

    if let Err(error) = fields::update_binding(&field, &resource, binding).await {
        invalid!(default_value => error.to_string());
    }

    inertia::flash("toast", format!("Updated `{}` on `{}`.", field.name, resource.name))?;

    Ok(Redirect::to(format!("/console/resources/{}", resource.name)))
}

pub async fn reorder(
    Params(name): Params<String>,
    Valid(input): Valid<ReorderFieldsInput>,
) -> laravel::Result<Redirect> {
    let resource = find_resource_or_404(&name).await?;
    let joined = resource.fields().joined().get().await?;
    let mut by_name = std::collections::HashMap::with_capacity(joined.len());
    for bound in joined {
        if bound.deleted_at.is_none() {
            by_name.insert(bound.model.name.clone(), bound);
        }
    }

    for (index, item) in input.fields.into_iter().enumerate() {
        let Some(bound) = by_name.remove(&item.field_name) else {
            continue;
        };
        let next_position = item.position.or_else(|| i32::try_from(index).ok());
        let binding = Binding {
            required: bound.join.required,
            sortable: bound.join.sortable,
            searchable: bound.join.searchable,
            unique: bound.join.unique,
            default_value: bound.join.default_value,
            validations: bound.join.validations,
            generated_from: bound.join.generated_from,
            section: item.section,
            position: next_position,
        };
        if let Err(error) = fields::update_binding(&bound.model, &resource, binding).await {
            invalid!(fields => error.to_string());
        }
    }

    inertia::flash("toast", format!("Saved field layout for `{}`.", resource.name))?;

    Ok(Redirect::to(format!("/console/resources/{}", resource.name)))
}

pub async fn destroy(Params((name, field_name)): Params<(String, String)>) -> laravel::Result<Redirect> {
    let resource = find_resource_or_404(&name).await?;
    let field = Field::query()
        .filter(Field::deleted_at.is_null() & Field::name.eq(field_name.as_str()))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    fields::detach(&field, &resource).await?;
    inertia::flash("toast", format!("Detached `{}` from `{}`.", field.name, resource.name))?;

    Ok(Redirect::to(format!("/console/resources/{}", resource.name)))
}

struct BindingDraft<'a> {
    field_type: &'a str,
    required: bool,
    sortable: bool,
    searchable: bool,
    unique: bool,
    raw_default: Option<&'a str>,
    raw_validations: Option<&'a str>,
    generated_from: Option<Value>,
    section: Option<String>,
    position: Option<i32>,
}

fn build_binding(draft: BindingDraft<'_>) -> laravel::Result<Binding> {
    let default_value = parse_default_value(draft.field_type, draft.raw_default)?;
    let validations = parse_optional_json(draft.raw_validations)?;

    Ok(Binding {
        required: draft.required,
        sortable: draft.sortable,
        searchable: draft.searchable,
        unique: draft.unique,
        default_value,
        validations,
        generated_from: draft.generated_from,
        section: draft.section,
        position: draft.position,
    })
}

fn parse_default_value(field_type: &str, raw: Option<&str>) -> laravel::Result<Option<Value>> {
    let Some(trimmed) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };

    let parsed = match field_type {
        "boolean" => match trimmed {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => invalid!(default_value => "Boolean default must be `true` or `false`."),
        },
        "number" => match trimmed.parse::<serde_json::Number>() {
            Ok(number) => Value::Number(number),
            Err(_) => invalid!(default_value => "Default value must be a valid number."),
        },
        "json" => match serde_json::from_str::<Value>(trimmed) {
            Ok(value) => value,
            Err(error) => invalid!(default_value => format!("Invalid JSON default: {error}")),
        },
        _ => Value::String(trimmed.to_string()),
    };

    Ok(Some(parsed))
}

fn parse_optional_json(raw: Option<&str>) -> laravel::Result<Option<Value>> {
    let Some(trimmed) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };

    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => Ok(Some(value)),
        Err(error) => invalid!(validations_json => format!("Invalid validation JSON: {error}")),
    }
}
