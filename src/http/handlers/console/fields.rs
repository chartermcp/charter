use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::actions::fields::{self, AUTH_USERS, CONTENT_TYPES, FieldInput, ON_DELETE, RELATION_TYPES};
use crate::http::handlers::console::resources::field_usage_map;
use crate::models::{Field, Resource};
use crate::support::relation::Relation;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldLibraryRow {
    pub id: Uuid,
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    pub sensitive: bool,
    pub used_by: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct SaveFieldInput {
    #[validate(required)]
    pub name: String,
    #[validate(required)]
    pub field_type: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    #[serde(default)]
    pub relation_resource: Option<String>,
    #[serde(default)]
    pub relation_type: Option<String>,
    #[serde(default)]
    pub relation_on_delete: Option<String>,
    #[serde(default)]
    pub sensitive: bool,
}

pub async fn index() -> laravel::Result<Page> {
    let usage_map = field_usage_map().await?;
    let rows = Field::all_live()
        .await?
        .into_iter()
        .map(|field| FieldLibraryRow {
            used_by: usage_map.get(&field.id).cloned().unwrap_or_default(),
            id: field.id,
            name: field.name,
            field_type: field.field_type,
            display_name: field.display_name,
            description: field.description,
            content_type: field.content_type,
            enum_values: field.enum_values,
            relations: field.relations.map(Relation::normalize),
            sensitive: field.sensitive,
            created_at: field.created_at.to_string(),
            updated_at: field.updated_at.to_string(),
        })
        .collect::<Vec<_>>();

    let mut relation_targets = Resource::all_live()
        .await?
        .into_iter()
        .map(|resource| resource.name)
        .collect::<Vec<_>>();
    relation_targets.push(AUTH_USERS.to_string());

    Ok(inertia::render(
        "console/fields/Index",
        props! {
            fields => rows,
            contentTypes => CONTENT_TYPES,
            relationTypes => RELATION_TYPES,
            onDeleteOptions => ON_DELETE,
            relationTargets => relation_targets,
        },
    ))
}

pub async fn store(Valid(input): Valid<SaveFieldInput>) -> laravel::Result<Redirect> {
    let field_input = to_field_input(input, None);
    let created = match fields::create(field_input).await {
        Ok(field) => field,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash("toast", format!("Created field `{}`.", created.name))?;

    Ok(Redirect::to("/console/fields"))
}

pub async fn update(Params(id): Params<Uuid>, Valid(input): Valid<SaveFieldInput>) -> laravel::Result<Redirect> {
    let field = Field::find_live_or_fail(id).await?;
    // The editor has no alias input, so carry over the stored one...
    let alias = field
        .relations
        .as_ref()
        .and_then(Relation::from_stored)
        .and_then(|relation| relation.name);
    let field_input = to_field_input(input, alias);
    let updated = match fields::update(id, field_input).await {
        Ok(field) => field,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash("toast", format!("Saved field `{}`.", updated.name))?;

    Ok(Redirect::to("/console/fields"))
}

pub async fn destroy(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let deleted = fields::delete(id).await?;
    inertia::flash("toast", format!("Soft-deleted field `{}`.", deleted.name))?;

    Ok(Redirect::to("/console/fields"))
}

fn to_field_input(input: SaveFieldInput, alias: Option<String>) -> FieldInput {
    let enum_values = if input.field_type == "enum" {
        let values = input
            .enum_values
            .unwrap_or_default()
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(Value::String)
            .collect::<Vec<_>>();
        Some(Value::Array(values))
    } else {
        None
    };

    let relations = if input.field_type == "relation" {
        let mut map = serde_json::Map::new();
        if let Some(resource) = input.relation_resource.filter(|value| !value.trim().is_empty()) {
            map.insert(String::from("resource"), json!(resource.trim()));
        }
        if let Some(relation_type) = input.relation_type.filter(|value| !value.trim().is_empty()) {
            map.insert(String::from("type"), json!(relation_type.trim()));
        }
        if let Some(alias) = alias {
            map.insert(String::from("name"), json!(alias));
        }
        if let Some(on_delete) = input.relation_on_delete.filter(|value| !value.trim().is_empty()) {
            map.insert(String::from("onDelete"), json!(on_delete.trim()));
        }
        Some(Value::Object(map))
    } else {
        None
    };

    FieldInput {
        name: input.name.trim().to_string(),
        content_type: Some(input.field_type),
        display_name: input
            .display_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        description: input.description.map(|value| value.trim().to_string()),
        enum_values,
        relations,
        sensitive: input.sensitive,
    }
}
