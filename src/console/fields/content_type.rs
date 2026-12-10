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
        Choice::new(Some("datetime"), "datetime")
            .hint("An ISO 8601 string, cast to a timestamp in SQL."),
        Choice::new(Some("timestamp"), "timestamp")
            .hint("Same ISO string shape as datetime in practice (Unix-style)."),
        Choice::new(Some("uuid"), "uuid").hint("A UUID string."),
        Choice::new(Some("json"), "json").hint("Arbitrary JSON."),
        Choice::new(Some("enum"), "enum").hint("One of a fixed set of strings. enumValues is required."),
        Choice::new(Some("relation"), "relation").hint(
            "A link to another resource. relations is required; onDelete is optional.",
        ),
    ]
}

pub async fn ask(console: &mut Console, current: Option<&str>) -> laravel::Result<Option<String>> {
    let default = match current {
        Some(value) if is_valid(value) => Some(*CONTENT_TYPES.iter().find(|&&ty| ty == value).unwrap()),
        _ => None,
    };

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
            "Invalid content type `{value}`. Expected one of: {}",
            CONTENT_TYPES.join(", ")
        ))),
    }
}

pub async fn ask_enum_values(
    console: &mut Console,
    current: Option<&Value>,
) -> laravel::Result<Value> {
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
            if values.split(',').map(str::trim).filter(|value| !value.is_empty()).count() == 0 {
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

pub async fn ask_relations(
    console: &mut Console,
    current: Option<&Value>,
) -> laravel::Result<Value> {
    let resources = Resource::all().await?;

    if resources.is_empty() {
        return Err(laravel::Error::msg(
            "Cannot configure a relation field without any resources. Create a resource first.",
        ));
    }

    let current_target = current
        .and_then(|value| value.get("target"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let current_cardinality = current
        .and_then(|value| value.get("cardinality"))
        .and_then(Value::as_str)
        .unwrap_or("to-one");
    let current_on_delete = current
        .and_then(|value| value.get("onDelete"))
        .and_then(Value::as_str);

    let options: Vec<(String, String)> = resources
        .into_iter()
        .map(|resource| {
            let label = format!("{} - {}", resource.name, resource.id);
            (resource.name, label)
        })
        .collect();

    let labels: Vec<String> = options.iter().map(|(_, label)| label.clone()).collect();
    let default_label = current_target
        .as_ref()
        .and_then(|target| {
            options
                .iter()
                .find(|(name, _)| name == target)
                .map(|(_, label)| label.clone())
        })
        .unwrap_or_else(|| labels[0].clone());

    let choice = console
        .ask("Target resource")
        .required(true)
        .default(default_label)
        .autocomplete({
            let options = options.clone();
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
            let labels = labels.clone();
            move |answer: &String| {
                if labels.iter().any(|label| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a resource from the list."))
                }
            }
        })
        .await?;

    let target = options
        .into_iter()
        .find(|(_, label)| label == &choice)
        .map(|(name, _)| name)
        .expect("choice was validated against options");

    let cardinality = console
        .choice(
            "Cardinality",
            [
                Choice::new("to-one", "to-one").hint("Stores a single UUID."),
                Choice::new("to-many", "to-many")
                    .hint("Stores a UUID array or uses a junction table."),
            ],
        )
        .default(if current_cardinality == "to-many" {
            "to-many"
        } else {
            "to-one"
        })
        .await?
        .to_string();

    let on_delete = console
        .choice(
            "onDelete (optional)",
            [
                Choice::new(None, "None"),
                Choice::new(Some("cascade"), "cascade"),
                Choice::new(Some("restrict"), "restrict"),
                Choice::new(Some("setNull"), "setNull"),
            ],
        )
        .default(match current_on_delete {
            Some("cascade") => Some("cascade"),
            Some("restrict") => Some("restrict"),
            Some("setNull") => Some("setNull"),
            _ => None,
        })
        .await?
        .map(str::to_string);

    let mut relations = json!({
        "target": target,
        "cardinality": cardinality,
    });

    if let Some(on_delete) = on_delete {
        relations
            .as_object_mut()
            .expect("relations object")
            .insert("onDelete".to_string(), Value::String(on_delete));
    }

    Ok(relations)
}
