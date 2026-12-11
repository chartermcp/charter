//! Shared resource ↔ field binding walkthrough for create and attach.

use std::sync::Arc;

use laravel::console::{Choice, Console};
use serde_json::{Map, Value, json};

use crate::models::{Field, Resource};
use crate::support::field_validations::{self, ArgKind, RuleSpec};

/// Values collected for a resource ↔ field binding.
#[derive(Clone, Debug)]
pub struct BindingInput {
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
}

impl BindingInput {
    pub fn rule_count(&self) -> usize {
        self.validations
            .as_ref()
            .and_then(Value::as_object)
            .map(|object| object.len())
            .unwrap_or(0)
    }
}

/// Walk through binding flags, validations, default value, and generated_from.
pub async fn ask(console: &mut Console, field: &Field, resource: &Resource) -> laravel::Result<BindingInput> {
    let required = console.confirm("Required on create?").default(false).await?;
    let sortable = console.confirm("Sortable?").default(false).await?;
    let searchable = console.confirm("Searchable?").default(false).await?;
    let unique = console.confirm("Unique?").default(false).await?;

    let validations = ask_validations(console, field).await?;
    let default_value = ask_default_value(console, field, validations.as_ref()).await?;
    let generated_from = ask_generated_from(console, field, resource).await?;

    Ok(BindingInput {
        required,
        sortable,
        searchable,
        unique,
        default_value,
        validations,
        generated_from,
    })
}

async fn ask_validations(console: &mut Console, field: &Field) -> laravel::Result<Option<Value>> {
    let allowed = field_validations::allowed_rules(&field.field_type);

    if allowed.is_empty() {
        if field.field_type == "enum"
            && let Some(values) = enum_strings(field)
            && console
                .confirm("Enforce one_of from enum values?")
                .default(true)
                .await?
        {
            let mut object = Map::new();
            object.insert(
                "one_of".to_string(),
                Value::Array(values.into_iter().map(Value::String).collect()),
            );
            return Ok(Some(Value::Object(object)));
        }

        return Ok(None);
    }

    let choices: Vec<Choice<&'static str>> = allowed
        .iter()
        .map(|spec| Choice::new(spec.name, spec.label).hint(spec.hint))
        .collect();

    let selected = console.multiselect("Validation rules (optional)", choices).await?;

    if selected.is_empty() {
        return Ok(None);
    }

    let mut object = Map::new();

    for name in selected {
        let spec = field_validations::rule_spec(&field.field_type, name)
            .expect("BUG: multiselect only returns allowed rules");
        let args = ask_rule_args(console, spec).await?;
        object.insert(name.to_string(), args);
    }

    let parsed =
        field_validations::parse_validations(&field.field_type, &Value::Object(object)).map_err(laravel::Error::msg)?;

    Ok(Some(Value::Object(parsed)))
}

async fn ask_rule_args(console: &mut Console, spec: &RuleSpec) -> laravel::Result<Value> {
    match spec.args {
        ArgKind::None => Ok(Value::Bool(true)),
        ArgKind::Usize | ArgKind::DecimalPlaces => {
            let raw = console
                .ask(format!("{} value", spec.name))
                .required(true)
                .validate(|value| {
                    value
                        .parse::<usize>()
                        .map(|_| ())
                        .map_err(|_| String::from("Enter a non-negative integer"))
                })
                .await?;
            Ok(Value::Number(
                raw.parse::<u64>()
                    .expect("BUG: validated usize must parse as u64")
                    .into(),
            ))
        }
        ArgKind::Number => {
            let raw = console
                .ask(format!("{} value", spec.name))
                .required(true)
                .validate(|value| parse_number(value).map(|_| ()))
                .await?;
            Ok(number_value(&raw)?)
        }
        ArgKind::Between => {
            let min = console
                .ask("between min")
                .required(true)
                .validate(|value| parse_number(value).map(|_| ()))
                .await?;
            let max = console
                .ask("between max")
                .required(true)
                .validate({
                    let min = min.clone();
                    move |value: &String| -> Result<(), String> {
                        parse_number(value)?;
                        let pair = Value::Array(vec![number_value_sync(&min)?, number_value_sync(value)?]);
                        field_validations::parse_validations(
                            "number",
                            &Value::Object(Map::from_iter([("between".to_string(), pair)])),
                        )?;
                        Ok(())
                    }
                })
                .await?;
            Ok(Value::Array(vec![number_value(&min)?, number_value(&max)?]))
        }
        ArgKind::MultipleOf => {
            let raw = console
                .ask(format!("{} value", spec.name))
                .required(true)
                .validate(|value| -> Result<(), String> {
                    parse_number(value)?;
                    let number = number_value_sync(value)?;
                    field_validations::parse_validations(
                        "number",
                        &Value::Object(Map::from_iter([("multiple_of".to_string(), number)])),
                    )?;
                    Ok(())
                })
                .await?;
            Ok(number_value(&raw)?)
        }
        ArgKind::Regex => {
            let pattern = console
                .ask("regex pattern")
                .required(true)
                .validate(|value| field_validations::validate_regex_pattern(value))
                .await?;
            Ok(Value::String(pattern))
        }
    }
}

async fn ask_default_value(
    console: &mut Console,
    field: &Field,
    validations: Option<&Value>,
) -> laravel::Result<Option<Value>> {
    loop {
        let raw = console.ask("Default value (optional)").required(false).await?;

        if raw.is_empty() {
            return Ok(None);
        }

        let value = match field_validations::coerce_default_value(&field.field_type, &raw) {
            Ok(value) => value,
            Err(error) => {
                console.error(error);
                continue;
            }
        };

        if let Err(error) = field_validations::type_check_default(&field.field_type, &value) {
            console.error(error);
            continue;
        }

        if let Some(Value::Object(rules)) = validations
            && let Err(error) = field_validations::validate_value(&field.name, &value, rules).await
        {
            console.error(error);
            continue;
        }

        return Ok(Some(value));
    }
}

async fn ask_generated_from(
    console: &mut Console,
    field: &Field,
    resource: &Resource,
) -> laravel::Result<Option<Value>> {
    let siblings = resource
        .fields()
        .joined()
        .get()
        .await?
        .into_iter()
        .filter(|bound| bound.id != field.id)
        .collect::<Vec<_>>();

    if siblings.is_empty() {
        return Ok(None);
    }

    if !console
        .confirm("Generate this field from another field?")
        .default(false)
        .await?
    {
        return Ok(None);
    }

    let labels = Arc::new(
        siblings
            .iter()
            .map(|sibling| format!("{} - {}", sibling.name, sibling.id))
            .collect::<Vec<_>>(),
    );

    let choice = console
        .ask("Source field")
        .required(true)
        .autocomplete({
            let labels = Arc::clone(&labels);
            move |input: &str| {
                let input = input.to_lowercase();
                labels
                    .iter()
                    .filter(|label| label.to_lowercase().contains(&input))
                    .cloned()
                    .collect()
            }
        })
        .validate({
            let labels = Arc::clone(&labels);
            move |answer: &String| {
                if labels.iter().any(|label| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a field from the list."))
                }
            }
        })
        .await?;

    let source = siblings
        .into_iter()
        .find(|sibling| format!("{} - {}", sibling.name, sibling.id) == choice)
        .expect("BUG: choice was validated against options");

    let transform = console
        .choice(
            "Transform",
            [
                Choice::new("slug", "slug").hint("URL-safe slug from the source."),
                Choice::new("lowercase", "lowercase").hint("Lowercase copy."),
                Choice::new("uppercase", "uppercase").hint("Uppercase copy."),
                Choice::new("trim", "trim").hint("Trim whitespace."),
                Choice::new("prefix", "prefix").hint("Prefix the source value."),
                Choice::new("suffix", "suffix").hint("Suffix the source value."),
            ],
        )
        .await?
        .to_string();

    let mut generated = json!({
        "transform": transform,
        "field": source.name,
    });

    if transform == "prefix" {
        let prefix = console.ask("Prefix").required(true).await?;
        generated
            .as_object_mut()
            .expect("BUG: generated json! produced an object")
            .insert("prefix".to_string(), Value::String(prefix));
    } else if transform == "suffix" {
        let suffix = console.ask("Suffix").required(true).await?;
        generated
            .as_object_mut()
            .expect("BUG: generated json! produced an object")
            .insert("suffix".to_string(), Value::String(suffix));
    }

    Ok(Some(generated))
}

fn enum_strings(field: &Field) -> Option<Vec<String>> {
    field.enum_values.as_ref().and_then(Value::as_array).map(|values| {
        values
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect()
    })
}

fn parse_number(value: &str) -> Result<(), String> {
    if value.parse::<i64>().is_ok() || value.parse::<f64>().is_ok() {
        Ok(())
    } else {
        Err(String::from("Enter a number"))
    }
}

fn number_value_sync(raw: &str) -> Result<Value, String> {
    if let Ok(n) = raw.parse::<i64>() {
        Ok(Value::Number(n.into()))
    } else if let Ok(n) = raw.parse::<f64>() {
        serde_json::Number::from_f64(n)
            .map(Value::Number)
            .ok_or_else(|| String::from("Enter a finite number"))
    } else {
        Err(String::from("Enter a number"))
    }
}

fn number_value(raw: &str) -> laravel::Result<Value> {
    number_value_sync(raw).map_err(laravel::Error::msg)
}
