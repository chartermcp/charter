use std::collections::HashMap;

use fastrand::Rng;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

use crate::support::field_validations;
use crate::support::registry::{FieldDef, FieldKind, ResourceDef};

const ADJECTIVES: [&str; 16] = [
    "quick", "bright", "quiet", "modern", "rustic", "compact", "golden", "silent", "vivid", "gentle", "bold",
    "classic", "durable", "fresh", "smart", "plain",
];
const NOUNS: [&str; 16] = [
    "river", "lantern", "garden", "engine", "market", "window", "bridge", "pattern", "signal", "harbor", "orchard",
    "compass", "ledger", "meadow", "anchor", "circuit",
];
const FIRST_NAMES: [&str; 10] = [
    "Ava", "Liam", "Noor", "Mateo", "Sofia", "Kenji", "Amara", "Lucas", "Priya", "Omar",
];
const LAST_NAMES: [&str; 10] = [
    "Nguyen", "Garcia", "Okafor", "Schmidt", "Rossi", "Tanaka", "Silva", "Khan", "Murphy", "Larsen",
];
const COUNTRIES: [&str; 8] = ["US", "CA", "GB", "DE", "FR", "JP", "BR", "AU"];
const PRODUCT_NAMES: [&str; 16] = [
    "Mechanical Keyboard",
    "Rust in Production",
    "MCP Architecture",
    "USB-C Dock",
    "Strategy Board Game",
    "Modern PostgreSQL",
    "Noise-Canceling Headphones",
    "Cast Iron Skillet",
    "Portable DAC",
    "Linen Duvet Cover",
    "Wooden Train Set",
    "Ceramic Mug Set",
    "Standing Desk",
    "Field Notebook",
    "Wool Throw",
    "Travel Adapter",
];
const PRODUCT_EDITIONS: [&str; 6] = ["Compact", "Pro", "Max", "Air", "Studio", "SE"];
const METADATA_COLORS: [&str; 6] = ["sand", "forest", "obsidian", "chalk", "navy", "rust"];
const WARRANTY_MONTHS: [u8; 3] = [12, 24, 36];
const VALUE_ATTEMPTS: usize = 25;

/// What a record is generated against.
pub struct Setting<'a> {
    /// Resource the record belongs to, so names can follow that catalog.
    pub resource: &'a str,
    /// The user every user relation on the record points at.
    pub owner: Uuid,
    /// Ids of already seeded records, by resource name, for relations between resources.
    pub related: &'a HashMap<String, Vec<Uuid>>,
    /// Position of the record in its resource, which keeps unique fields unique.
    pub index: usize,
}

/// A record's attributes: random, but within the validations bound to each field.
pub async fn record(
    resource: &ResourceDef,
    setting: &Setting<'_>,
    rng: &mut Rng,
) -> laravel::Result<Map<String, Value>> {
    let mut attributes = Map::new();

    // Slugs follow the title, so they are made last.
    let fields = resource
        .fields
        .iter()
        .filter(|field| field.name != "slug")
        .chain(resource.field("slug"));

    for field in fields {
        if !field.required && !field.unique && rng.u8(..100) < 15 {
            if let Some(default) = &field.default_value {
                attributes.insert(field.name.clone(), default.clone());
            }
            continue;
        }

        let value = if field.name == "slug" {
            Some(json!(fit(slug(&attributes, setting.index, rng), &field.validations)))
        } else {
            value(field, setting, rng).await?
        };

        if let Some(value) = value {
            attributes.insert(field.name.clone(), value);
        } else if field.required {
            return Err(laravel::Error::msg(format!(
                "could not generate a valid value for required field `{}` of `{}`",
                field.name, resource.name
            )));
        }
    }

    Ok(attributes)
}

fn slug(attributes: &Map<String, Value>, index: usize, rng: &mut Rng) -> String {
    let title = attributes
        .get("title")
        .and_then(Value::as_str)
        .map_or_else(|| words(rng, 3..=5), str::to_string);
    let slug = title
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    format!("{slug}-{index}")
}

/// A value that passes the field's validations, or `None` when none was found.
async fn value(field: &FieldDef, setting: &Setting<'_>, rng: &mut Rng) -> laravel::Result<Option<Value>> {
    if let Some(default) = &field.default_value
        && rng.u8(..4) == 0
    {
        return Ok(Some(default.clone()));
    }

    for _ in 0..VALUE_ATTEMPTS {
        let candidate = sample(field, setting, rng);

        if field.validations.is_empty()
            || field_validations::validate_value(&field.name, &candidate, &field.validations)
                .await
                .is_ok()
        {
            return Ok(Some(candidate));
        }
    }

    Ok(None)
}

fn sample(field: &FieldDef, setting: &Setting<'_>, rng: &mut Rng) -> Value {
    if field.to_many {
        let ids = (0..rng.usize(1..=3))
            .map(|_| related_id(field, setting, rng))
            .collect::<Vec<_>>();
        return json!(ids);
    }

    match field.kind {
        FieldKind::String | FieldKind::Text | FieldKind::Other => text(field, setting, rng),
        FieldKind::Number | FieldKind::Timestamp => number(field, rng),
        FieldKind::Boolean => json!(rng.bool()),
        FieldKind::Datetime => datetime(field, rng),
        FieldKind::Uuid => json!(laravel::str::uuid7().to_string()),
        FieldKind::Json => document(field, rng),
        FieldKind::Enum => json!(rng.choice(allowed_values(field).iter())),
        FieldKind::Relation => json!(related_id(field, setting, rng)),
    }
}

fn allowed_values(field: &FieldDef) -> Vec<String> {
    field
        .validations
        .get("one_of")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_else(|| field.enum_values.clone())
}

/// The record owner for a user relation, an earlier record for another resource, or a random id.
fn related_id(field: &FieldDef, setting: &Setting<'_>, rng: &mut Rng) -> String {
    let target = field.relation.as_ref().map(|relation| relation.resource.as_str());

    let id = match target {
        Some("auth_users") => setting.owner,
        Some(resource) => setting
            .related
            .get(resource)
            .and_then(|ids| rng.choice(ids.iter()))
            .copied()
            .unwrap_or_else(laravel::str::uuid7),
        None => laravel::str::uuid7(),
    };

    id.to_string()
}

fn text(field: &FieldDef, setting: &Setting<'_>, rng: &mut Rng) -> Value {
    let index = setting.index;

    let text = match field.name.as_str() {
        "title" | "subject" => capitalize(&words(rng, 3..=6)),
        "name" if setting.resource == "products" => product_name(setting.index),
        "name" => capitalize(&format!("{} {}", pick(rng, &ADJECTIVES), pick(rng, &NOUNS))),
        "full_name" => format!("{} {}", pick(rng, &FIRST_NAMES), pick(rng, &LAST_NAMES)),
        "email" => format!(
            "{}.{}{index}@example.com",
            pick(rng, &FIRST_NAMES).to_lowercase(),
            pick(rng, &LAST_NAMES).to_lowercase()
        ),
        "phone" => format!("+1 555 {:03} {:04}", rng.u16(100..=999), rng.u16(..10_000)),
        "website" => format!("https://www.{}-{index}.example.com", pick(rng, &NOUNS)),
        "country_code" => pick(rng, &COUNTRIES).to_string(),
        "sku" => format!("{}-{index:04}", letters(rng, 3)),
        "reference" => format!("ORD{index:05}"),
        _ if field.kind == FieldKind::Text => sentences(rng, 1..=3),
        _ => capitalize(&words(rng, 2..=4)),
    };

    json!(fit(text, &field.validations))
}

/// Bring a string within the length and case rules, which generic text does not know about.
fn fit(mut text: String, rules: &Map<String, Value>) -> String {
    if rules.contains_key("lowercase") {
        text = text.to_lowercase();
    }
    if rules.contains_key("uppercase") {
        text = text.to_uppercase();
    }

    if let Some(max) = rules.get("max_length").and_then(Value::as_u64) {
        let max = usize::try_from(max).unwrap_or(usize::MAX);
        text = text.chars().take(max).collect();
    }
    if let Some(min) = rules.get("min_length").and_then(Value::as_u64) {
        let min = usize::try_from(min).unwrap_or(usize::MAX);
        let missing = min.saturating_sub(text.chars().count());
        text.extend(std::iter::repeat_n('x', missing));
    }

    text
}

fn number(field: &FieldDef, rng: &mut Rng) -> Value {
    let rules = &field.validations;
    let bound = |name: &str, position: usize| match rules.get(name)? {
        Value::Array(pair) => pair.get(position)?.as_f64(),
        value if position == 0 => value.as_f64(),
        _ => None,
    };

    let cap = match field.name.as_str() {
        "price" => 500.0,
        "total" => 2_000.0,
        "stock" => 500.0,
        "view_count" => 50_000.0,
        "estimate_hours" => 40.0,
        _ => 1_000.0,
    };

    let low = bound("between", 0).or_else(|| bound("min_value", 0)).unwrap_or(0.0);
    let high = bound("between", 1)
        .or_else(|| rules.get("max_value").and_then(Value::as_f64))
        .unwrap_or(cap)
        .min(cap.max(low));

    if let Some(step) = rules.get("multiple_of").and_then(Value::as_f64) {
        let first = (low / step).ceil() as i64;
        let last = ((high / step).floor() as i64).max(first);

        return json!(rng.i64(first..=last) as f64 * step);
    }

    if matches!(field.name.as_str(), "price" | "total") {
        let amount = low + rng.f64() * (high - low);

        return json!((amount * 100.0).round() / 100.0);
    }

    let low_i = low.ceil() as i64;
    let high_i = (high.floor() as i64).max(low_i);
    json!(rng.i64(low_i..=high_i))
}

fn datetime(field: &FieldDef, rng: &mut Rng) -> Value {
    let rules = &field.validations;

    let days = if rules.contains_key("after_today") || rules.contains_key("today_or_after") {
        rng.i64(1..=60)
    } else if rules.contains_key("before_today") || rules.contains_key("today_or_before") {
        -rng.i64(1..=365)
    } else {
        rng.i64(-365..=60)
    };
    let hours = rng.i64(0..24) * days.signum();

    let at = laravel::now()
        .checked_add(days.days())
        .and_then(|at| at.checked_add(hours.hours()))
        .unwrap_or_else(|_| laravel::now());

    json!(at.timestamp().to_string())
}

fn document(field: &FieldDef, rng: &mut Rng) -> Value {
    match field.name.as_str() {
        "tags" => json!((0..rng.usize(1..=3)).map(|_| pick(rng, &NOUNS)).collect::<Vec<_>>()),
        "metadata" => json!({
            "color": pick(rng, &METADATA_COLORS),
            "weight_kg": f64::from(rng.u8(1..=80)) / 10.0,
            "warranty_months": WARRANTY_MONTHS[rng.usize(..WARRANTY_MONTHS.len())],
        }),
        _ => json!({ "color": pick(rng, &ADJECTIVES), "weight_kg": rng.u8(1..=50) }),
    }
}

fn product_name(index: usize) -> String {
    let name = PRODUCT_NAMES[index % PRODUCT_NAMES.len()];
    let edition = PRODUCT_EDITIONS[(index / PRODUCT_NAMES.len()) % PRODUCT_EDITIONS.len()];

    format!("{name} {edition}")
}

fn pick<'a>(rng: &mut Rng, items: &[&'a str]) -> &'a str {
    items[rng.usize(..items.len())]
}

fn words(rng: &mut Rng, count: std::ops::RangeInclusive<usize>) -> String {
    (0..rng.usize(count))
        .map(|index| {
            if index % 2 == 0 {
                pick(rng, &ADJECTIVES)
            } else {
                pick(rng, &NOUNS)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sentences(rng: &mut Rng, count: std::ops::RangeInclusive<usize>) -> String {
    (0..rng.usize(count))
        .map(|_| format!("{}.", capitalize(&words(rng, 5..=10))))
        .collect::<Vec<_>>()
        .join(" ")
}

fn letters(rng: &mut Rng, count: usize) -> String {
    (0..count).map(|_| rng.u8(b'A'..=b'Z') as char).collect()
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();

    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
