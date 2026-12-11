//! Content-type prompts and CLI parsing for field commands.

use std::sync::Arc;

use laravel::console::{Choice, Console};
use serde_json::{Value, json};

use crate::models::Resource;

pub const CONTENT_TYPES: &[&str] = &[
    "string",
    "text",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "uuid",
    "json",
    "enum",
    "relation",
];

pub fn is_valid(value: &str) -> bool {
    CONTENT_TYPES.contains(&value)
}

pub fn optional_choices() -> [Choice<Option<&'static str>>; 11] {
    [
        Choice::new(None, "None").hint("Leave content type unset."),
        Choice::new(Some("string"), "string")
            .hint("Short text, max 255 characters. Supports minLength, maxLength and pattern."),
        Choice::new(Some("text"), "text")
            .hint("Long text, max 65,536 characters. Same length and pattern rules as string."),
        Choice::new(Some("number"), "number").hint("A JSON number. Supports integer, min and max."),
        Choice::new(Some("boolean"), "boolean").hint("True or false."),
        Choice::new(Some("datetime"), "datetime").hint("An ISO 8601 string, cast to a timestamp in SQL."),
        Choice::new(Some("timestamp"), "timestamp").hint("Same ISO string shape as datetime in practice (Unix-style)."),
        Choice::new(Some("uuid"), "uuid").hint("A UUID string."),
        Choice::new(Some("json"), "json").hint("Arbitrary JSON."),
        Choice::new(Some("enum"), "enum").hint("One of a fixed set of strings. enumValues is required."),
        Choice::new(Some("relation"), "relation")
            .hint("A link to another resource. relations is required; onDelete is optional."),
    ]
}

pub async fn ask(console: &mut Console, current: Option<&str>) -> laravel::Result<Option<String>> {
    let default = current.and_then(|value| CONTENT_TYPES.iter().copied().find(|&ty| ty == value));

    Ok(console
        .choice("Content type (optional)", optional_choices())
        .default(default)
        .await?
        .map(str::to_string))
}

pub fn parse_arg(value: Option<String>) -> laravel::Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() || value == "none" => Ok(None),
        Some(value) if is_valid(&value) => Ok(Some(value)),
        Some(value) => Err(laravel::Error::msg(format!(
            "invalid content type `{value}`. expected one of: {}",
            CONTENT_TYPES.join(", ")
        ))),
    }
}

pub async fn ask_enum_values(console: &mut Console, current: Option<&Value>) -> laravel::Result<Value> {
    let default = current
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let mut prompt = console
        .ask("Enum values (comma-separated)")
        .required(true)
        .validate(|values| {
            if values
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .count()
                == 0
            {
                return Err(String::from("Provide at least one enum value"));
            }

            Ok(())
        });

    if !default.is_empty() {
        prompt = prompt.default(default);
    }

    let values = prompt.await?;

    Ok(json!(
        values
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
    ))
}

pub async fn ask_relations(console: &mut Console, current: Option<&Value>) -> laravel::Result<Value> {
    let resources = Resource::all_live().await?;

    if resources.is_empty() {
        return Err(laravel::Error::msg(
            "cannot configure a relation field without any resources. create a resource first",
        ));
    }

    let current_target = current
        .and_then(|value| value.get("resource").or_else(|| value.get("target")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let current_type = current
        .and_then(|value| value.get("type").or_else(|| value.get("cardinality")))
        .and_then(Value::as_str)
        .map(|value| match value {
            "to-one" | "many-to-one" => "many-to-one",
            "one-to-one" => "one-to-one",
            "to-many" | "one-to-many" => "one-to-many",
            "many-to-many" => "many-to-many",
            _ => "many-to-one",
        })
        .unwrap_or("many-to-one");
    let current_name = current
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let current_on_delete = current.and_then(|value| value.get("onDelete")).and_then(Value::as_str);

    let options = Arc::new(
        resources
            .into_iter()
            .map(|resource| {
                let label = format!("{} - {}", resource.name, resource.id);
                (resource.name, label)
            })
            .collect::<Vec<_>>(),
    );

    let default_label = current_target
        .as_ref()
        .and_then(|target| {
            options
                .iter()
                .find(|(name, _)| name == target)
                .map(|(_, label)| label.clone())
        })
        .unwrap_or_else(|| {
            options
                .first()
                .map(|(_, label)| label.clone())
                .expect("BUG: resources was non-empty before building options")
        });

    let choice = console
        .ask("Target resource")
        .required(true)
        .default(default_label)
        .autocomplete({
            let options = Arc::clone(&options);
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(name, _)| name.to_lowercase().contains(&input))
                    .map(|(_, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let options = Arc::clone(&options);
            move |answer: &String| {
                if options.iter().any(|(_, label)| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a resource from the list."))
                }
            }
        })
        .await?;

    let resource = options
        .iter()
        .find(|(_, label)| label == &choice)
        .map(|(name, _)| name.clone())
        .expect("BUG: choice was validated against options");

    let relation_type = console
        .choice(
            "Relation type",
            [
                Choice::new("many-to-one", "many-to-one").hint("Many records point at one target."),
                Choice::new("one-to-one", "one-to-one").hint("Unique foreign key to one target."),
                Choice::new("one-to-many", "one-to-many").hint("Parent holds an array of child UUIDs."),
                Choice::new("many-to-many", "many-to-many").hint("Either side links to many via a junction table."),
            ],
        )
        .default(current_type)
        .await?
        .to_string();

    let relation_name = console
        .ask("Include alias (optional)")
        .required(false)
        .default(current_name.unwrap_or_default())
        .await?;

    let on_delete = console
        .choice(
            "onDelete",
            [
                Choice::new("cascade", "cascade").hint("Soft-delete dependents (default)."),
                Choice::new("restrict", "restrict").hint("Refuse delete while dependents exist."),
                Choice::new("none", "none").hint("Leave dependents alone."),
            ],
        )
        .default(match current_on_delete {
            Some("restrict") => "restrict",
            Some("none") => "none",
            _ => "cascade",
        })
        .await?
        .to_string();

    let mut relations = json!({
        "resource": resource,
        "type": relation_type,
        "onDelete": on_delete,
    });

    if !relation_name.is_empty() {
        relations
            .as_object_mut()
            .expect("BUG: relations json! produced an object")
            .insert("name".to_string(), Value::String(relation_name));
    }

    Ok(relations)
}
