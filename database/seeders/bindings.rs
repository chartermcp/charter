use fastrand::Rng;
use serde_json::{Map, Value, json};

use crate::actions::fields::Binding;
use crate::models::Field;

/// Build a binding with randomly chosen flags and validation rules that suit the field's name and type.
///
/// `siblings` are the fields already bound to the resource, which `generated_from` may read.
pub fn binding(field: &Field, siblings: &[String], rng: &mut Rng) -> Binding {
    let name = field.name.as_str();
    let kind = field.field_type.as_str();
    let mut rules = Map::new();

    let default_value = match kind {
        "string" | "text" => {
            text_rules(name, kind, rng, &mut rules);
            None
        }
        "number" => number_rules(name, rng, &mut rules),
        "datetime" => {
            datetime_rules(name, rng, &mut rules);
            None
        }
        "relation" => {
            rules.insert("uuid".into(), json!(true));
            None
        }
        "enum" => enum_rules(field, rng, &mut rules),
        "boolean" => rng.bool().then(|| Value::Bool(rng.bool())),
        _ => None,
    };

    let unique = !field.sensitive && matches!(name, "slug" | "sku" | "email" | "reference");
    let generated_from =
        (!field.sensitive && name == "slug" && siblings.iter().any(|sibling| sibling == "title") && rng.bool())
            .then(|| json!({ "transform": "slug", "field": "title" }));
    let identifying = matches!(
        name,
        "title" | "name" | "sku" | "full_name" | "email" | "subject" | "notes" | "reference"
    );

    Binding {
        required: unique || rng.u8(..100) < 60,
        sortable: !field.sensitive
            && matches!(kind, "string" | "number" | "datetime" | "enum" | "boolean")
            && rng.bool(),
        searchable: !field.sensitive && (identifying || (matches!(kind, "string" | "text") && rng.bool())),
        unique,
        default_value: default_value.filter(|_| !unique),
        validations: (!rules.is_empty()).then_some(Value::Object(rules)),
        generated_from,
        section: None,
        position: None,
    }
}

fn text_rules(name: &str, kind: &str, rng: &mut Rng, rules: &mut Map<String, Value>) {
    match name {
        "email" => {
            rules.insert("email".into(), json!(true));
            rules.insert("max_length".into(), json!(rng.usize(100..=254)));
            if rng.bool() {
                rules.insert("lowercase".into(), json!(true));
            }
        }
        "website" => {
            rules.insert("url".into(), json!(true));
            rules.insert("max_length".into(), json!(rng.usize(200..=500)));
        }
        "slug" => {
            rules.insert("alpha_dash".into(), json!(true));
            rules.insert("lowercase".into(), json!(true));
            rules.insert("max_length".into(), json!(rng.usize(60..=120)));
        }
        "phone" => {
            rules.insert("regex".into(), json!(r"^\+?[0-9 ()-]{7,20}$"));
        }
        "sku" => {
            rules.insert("regex".into(), json!("^[A-Z]{3}-[0-9]{4}$"));
        }
        "country_code" => {
            rules.insert("alpha".into(), json!(true));
            rules.insert("uppercase".into(), json!(true));
            rules.insert("min_length".into(), json!(2));
            rules.insert("max_length".into(), json!(2));
        }
        "reference" => {
            rules.insert("alpha_num".into(), json!(true));
            rules.insert("uppercase".into(), json!(true));
            rules.insert("min_length".into(), json!(6));
            rules.insert("max_length".into(), json!(rng.usize(8..=12)));
        }
        _ if kind == "text" => {
            if rng.bool() {
                rules.insert("min_length".into(), json!(rng.usize(1..=20)));
            }
            rules.insert("max_length".into(), json!(rng.usize(500..=5000)));
        }
        _ => {
            if rng.bool() {
                rules.insert("min_length".into(), json!(rng.usize(1..=3)));
            }
            rules.insert("max_length".into(), json!(rng.usize(60..=255)));
        }
    }
}

/// Returns a default that satisfies the rules it adds.
fn number_rules(name: &str, rng: &mut Rng, rules: &mut Map<String, Value>) -> Option<Value> {
    let (low, high) = match name {
        "price" => (0, rng.i64(1_000..=100_000)),
        "stock" => (0, rng.i64(100..=10_000)),
        "total" => (0, rng.i64(5_000..=500_000)),
        "view_count" => (0, rng.i64(1_000_000..=10_000_000)),
        "estimate_hours" => (1, rng.i64(40..=200)),
        "discount_percent" => (0, 100),
        _ => (0, rng.i64(100..=1_000)),
    };

    match rng.u8(..3) {
        0 => {
            rules.insert("between".into(), json!([low, high]));
        }
        1 => {
            rules.insert("min_value".into(), json!(low));
            rules.insert("max_value".into(), json!(high));
        }
        _ => {
            rules.insert("min_value".into(), json!(low));
        }
    }

    match name {
        "discount_percent" if rng.bool() => {
            rules.insert("multiple_of".into(), json!(5));
        }
        "estimate_hours" if rng.bool() => {
            rules.insert("multiple_of".into(), json!(0.5));
        }
        _ => {}
    }

    (rng.u8(..3) == 0).then(|| json!(low))
}

fn datetime_rules(name: &str, rng: &mut Rng, rules: &mut Map<String, Value>) {
    rules.insert("datetime".into(), json!(true));

    let temporal = match name {
        "due_at" => "after_today",
        "published_at" | "placed_at" => "today_or_before",
        _ => return,
    };

    if rng.bool() {
        rules.insert(temporal.into(), json!(true));
    }
}

/// Restricts most enums to a random subset of their values. Returns a default from the allowed values.
fn enum_rules(field: &Field, rng: &mut Rng, rules: &mut Map<String, Value>) -> Option<Value> {
    let values = enum_values(field);
    let mut allowed = values.clone();

    if values.len() > 2 && rng.u8(..10) < 7 {
        rng.shuffle(&mut allowed);
        allowed.truncate(rng.usize(2..=values.len()));
        allowed.sort_by_key(|value| values.iter().position(|candidate| candidate == value));
        rules.insert("one_of".into(), json!(allowed));
    }

    (rng.u8(..10) < 6).then(|| json!(rng.choice(&allowed)))
}

pub fn enum_values(field: &Field) -> Vec<String> {
    field
        .enum_values
        .as_ref()
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}
