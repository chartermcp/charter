use laravel::validation::{Rule, Rules, ValidationError};
use serde_json::{Map, Number, Value};

/// How a rule asks for / stores its argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArgKind {
    None,
    Usize,
    Number,
    Between,
    DecimalPlaces,
    MultipleOf,
    Regex,
}

/// A Laravel validation rule offered for a field type.
#[derive(Clone, Copy, Debug)]
pub struct RuleSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub args: ArgKind,
}

const STRING_RULES: &[RuleSpec] = &[
    RuleSpec {
        name: "min_length",
        label: "min_length",
        hint: "Minimum character length.",
        args: ArgKind::Usize,
    },
    RuleSpec {
        name: "max_length",
        label: "max_length",
        hint: "Maximum character length.",
        args: ArgKind::Usize,
    },
    RuleSpec {
        name: "email",
        label: "email",
        hint: "Must be an email address.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "url",
        label: "url",
        hint: "Must be an http(s) URL.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "alpha",
        label: "alpha",
        hint: "Letters only.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "alpha_num",
        label: "alpha_num",
        hint: "Letters and numbers.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "alpha_dash",
        label: "alpha_dash",
        hint: "Letters, numbers, dashes, and underscores.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "regex",
        label: "regex",
        hint: "Must match a Rust regex pattern.",
        args: ArgKind::Regex,
    },
    RuleSpec {
        name: "lowercase",
        label: "lowercase",
        hint: "Must already be lowercase.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "uppercase",
        label: "uppercase",
        hint: "Must already be uppercase.",
        args: ArgKind::None,
    },
];

const NUMBER_RULES: &[RuleSpec] = &[
    RuleSpec {
        name: "min_value",
        label: "min_value",
        hint: "Minimum numeric value.",
        args: ArgKind::Number,
    },
    RuleSpec {
        name: "max_value",
        label: "max_value",
        hint: "Maximum numeric value.",
        args: ArgKind::Number,
    },
    RuleSpec {
        name: "between",
        label: "between",
        hint: "Inclusive numeric range.",
        args: ArgKind::Between,
    },
    RuleSpec {
        name: "decimal",
        label: "decimal",
        hint: "Exact number of decimal places.",
        args: ArgKind::DecimalPlaces,
    },
    RuleSpec {
        name: "multiple_of",
        label: "multiple_of",
        hint: "Must be a multiple of this number.",
        args: ArgKind::MultipleOf,
    },
];

const DATETIME_RULES: &[RuleSpec] = &[
    RuleSpec {
        name: "datetime",
        label: "datetime",
        hint: "RFC 3339 timestamp with offset.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "after_today",
        label: "after_today",
        hint: "A date after today.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "before_today",
        label: "before_today",
        hint: "A date before today.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "today_or_after",
        label: "today_or_after",
        hint: "Today or a later date.",
        args: ArgKind::None,
    },
    RuleSpec {
        name: "today_or_before",
        label: "today_or_before",
        hint: "Today or an earlier date.",
        args: ArgKind::None,
    },
];

const TIMESTAMP_RULES: &[RuleSpec] = &[
    RuleSpec {
        name: "min_value",
        label: "min_value",
        hint: "Minimum numeric timestamp.",
        args: ArgKind::Number,
    },
    RuleSpec {
        name: "max_value",
        label: "max_value",
        hint: "Maximum numeric timestamp.",
        args: ArgKind::Number,
    },
];

const UUID_RULES: &[RuleSpec] = &[RuleSpec {
    name: "uuid",
    label: "uuid",
    hint: "Canonical UUID string.",
    args: ArgKind::None,
}];

const JSON_RULES: &[RuleSpec] = &[RuleSpec {
    name: "json",
    label: "json",
    hint: "Valid JSON text.",
    args: ArgKind::None,
}];

/// Rules operators may pick for this field type.
pub fn allowed_rules(field_type: &str) -> &'static [RuleSpec] {
    match field_type {
        "string" | "text" => STRING_RULES,
        "number" => NUMBER_RULES,
        "boolean" => &[],
        "datetime" => DATETIME_RULES,
        "timestamp" => TIMESTAMP_RULES,
        "uuid" | "relation" => UUID_RULES,
        "json" => JSON_RULES,
        "enum" => &[],
        _ => &[],
    }
}

pub fn rule_spec(field_type: &str, name: &str) -> Option<&'static RuleSpec> {
    allowed_rules(field_type).iter().find(|spec| spec.name == name)
}

/// Parse stored validations JSON for a field type into a normalized object.
pub fn parse_validations(field_type: &str, value: &Value) -> Result<Map<String, Value>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| String::from("validations must be a JSON object"))?;

    let mut parsed = Map::new();

    for (name, args) in object {
        if name == "required" {
            return Err(String::from(
                "`required` belongs on the binding flag, not in validations",
            ));
        }

        let Some(spec) = rule_spec(field_type, name) else {
            return Err(format!("rule `{name}` is not allowed for field type `{field_type}`"));
        };

        parsed.insert(name.clone(), normalize_args(spec, args)?);
    }

    Ok(parsed)
}

fn normalize_args(spec: &RuleSpec, args: &Value) -> Result<Value, String> {
    match spec.args {
        ArgKind::None => {
            if args.is_null() || args.as_bool() == Some(true) {
                Ok(Value::Bool(true))
            } else {
                Err(format!("rule `{}` does not take arguments", spec.name))
            }
        }
        ArgKind::Usize | ArgKind::DecimalPlaces => {
            let value = args
                .as_u64()
                .ok_or_else(|| format!("rule `{}` expects a non-negative integer", spec.name))?;
            Ok(Value::Number(Number::from(value)))
        }
        ArgKind::Number => json_number(args).ok_or_else(|| format!("rule `{}` expects a number", spec.name)),
        ArgKind::MultipleOf => {
            let number = json_number(args).ok_or_else(|| format!("rule `{}` expects a number", spec.name))?;
            let value = number
                .as_f64()
                .ok_or_else(|| format!("rule `{}` expects a number", spec.name))?;
            if value == 0.0 {
                return Err(format!("rule `{}` divisor cannot be zero", spec.name));
            }
            Ok(number)
        }
        ArgKind::Between => {
            let pair = args
                .as_array()
                .filter(|values| values.len() == 2)
                .ok_or_else(|| format!("rule `{}` expects [min, max]", spec.name))?;
            let min = json_number(&pair[0]).ok_or_else(|| format!("rule `{}` min must be a number", spec.name))?;
            let max = json_number(&pair[1]).ok_or_else(|| format!("rule `{}` max must be a number", spec.name))?;
            let min_n = min
                .as_f64()
                .ok_or_else(|| format!("rule `{}` min must be a number", spec.name))?;
            let max_n = max
                .as_f64()
                .ok_or_else(|| format!("rule `{}` max must be a number", spec.name))?;
            if min_n > max_n {
                return Err(format!(
                    "rule `{}` min ({min_n}) cannot be greater than max ({max_n})",
                    spec.name
                ));
            }
            Ok(Value::Array(vec![min, max]))
        }
        ArgKind::Regex => {
            let pattern = args
                .as_str()
                .ok_or_else(|| format!("rule `{}` expects a string pattern", spec.name))?;
            validate_regex_pattern(pattern)?;
            Ok(Value::String(pattern.to_string()))
        }
    }
}

/// Compile a regex pattern the same way Laravel's `Rule::regex` does.
pub fn validate_regex_pattern(pattern: &str) -> Result<(), String> {
    if pattern.is_empty() {
        return Err(String::from("regex pattern cannot be empty"));
    }

    Rule::regex(pattern)
        .map(|_| ())
        .map_err(|error| format!("invalid regex pattern: {error}"))
}

fn json_number(value: &Value) -> Option<Value> {
    if let Some(n) = value.as_i64() {
        Some(Value::Number(Number::from(n)))
    } else if let Some(n) = value.as_u64() {
        Some(Value::Number(Number::from(n)))
    } else if let Some(n) = value.as_f64() {
        Number::from_f64(n).map(Value::Number)
    } else {
        None
    }
}

/// Convert a validations object into Laravel `Rule` values.
pub fn to_laravel_rules(validations: &Map<String, Value>) -> Result<Vec<Rule>, String> {
    let mut rules = Vec::with_capacity(validations.len());

    for (name, args) in validations {
        rules.push(to_laravel_rule(name, args)?);
    }

    Ok(rules)
}

fn to_laravel_rule(name: &str, args: &Value) -> Result<Rule, String> {
    match name {
        "min_length" => Ok(Rule::min_length(as_usize(args, name)?)),
        "max_length" => Ok(Rule::max_length(as_usize(args, name)?)),
        "email" => Ok(Rule::email()),
        "url" => Ok(Rule::url(["http", "https"])),
        "alpha" => Ok(Rule::alpha()),
        "alpha_num" => Ok(Rule::alpha_num()),
        "alpha_dash" => Ok(Rule::alpha_dash()),
        "regex" => {
            let pattern = args
                .as_str()
                .ok_or_else(|| String::from("rule `regex` expects a string pattern"))?;
            Rule::regex(pattern).map_err(|error| error.to_string())
        }
        "lowercase" => Ok(Rule::lowercase()),
        "uppercase" => Ok(Rule::uppercase()),
        "min_value" => Ok(Rule::min_value(as_f64(args, name)?)),
        "max_value" => Ok(Rule::max_value(as_f64(args, name)?)),
        "between" => {
            let pair = args
                .as_array()
                .filter(|values| values.len() == 2)
                .ok_or_else(|| String::from("rule `between` expects [min, max]"))?;
            Ok(Rule::between(as_f64(&pair[0], name)?, as_f64(&pair[1], name)?))
        }
        "decimal" => Ok(Rule::decimal(as_usize(args, name)?)),
        "multiple_of" => Ok(Rule::multiple_of(as_f64(args, name)?)),
        "datetime" => Ok(Rule::datetime()),
        "after_today" => Ok(Rule::after_today()),
        "before_today" => Ok(Rule::before_today()),
        "today_or_after" => Ok(Rule::today_or_after()),
        "today_or_before" => Ok(Rule::today_or_before()),
        "uuid" => Ok(Rule::uuid(None)),
        "json" => Ok(Rule::json()),
        "one_of" => {
            let values = args
                .as_array()
                .ok_or_else(|| String::from("rule `one_of` expects an array of strings"))?
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| String::from("rule `one_of` values must be strings"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Rule::one_of(values))
        }
        other => Err(format!("unknown validation rule `{other}`")),
    }
}

fn as_usize(value: &Value, name: &str) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("rule `{name}` expects a non-negative integer"))
}

fn as_f64(value: &Value, name: &str) -> Result<f64, String> {
    value.as_f64().ok_or_else(|| format!("rule `{name}` expects a number"))
}

/// Coerce a raw console string into a JSON value for the field type.
pub fn coerce_default_value(field_type: &str, raw: &str) -> Result<Value, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(String::from("default value cannot be empty"));
    }

    match field_type {
        "string" | "text" | "enum" | "relation" | "uuid" | "datetime" => Ok(Value::String(raw.to_string())),
        "number" | "timestamp" => {
            if let Ok(n) = raw.parse::<i64>() {
                Ok(Value::Number(Number::from(n)))
            } else if let Ok(n) = raw.parse::<f64>() {
                Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| String::from("default value must be a finite number"))
            } else {
                Err(String::from("default value must be a number"))
            }
        }
        "boolean" => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(Value::Bool(false)),
            _ => Err(String::from("default value must be true or false")),
        },
        "json" => serde_json::from_str(raw).map_err(|error| format!("default value must be valid JSON: {error}")),
        other => Err(format!("unsupported field type `{other}` for default values")),
    }
}

/// Validate a value against Laravel rules for a field name.
pub async fn validate_value(field_name: &str, value: &Value, validations: &Map<String, Value>) -> Result<(), String> {
    let rules = to_laravel_rules(validations)?;
    if rules.is_empty() {
        return Ok(());
    }

    let mut input = Map::new();
    input.insert(field_name.to_string(), value.clone());

    match Rules::new().field(field_name, rules).validate(&input).await {
        Ok(()) => Ok(()),
        Err(ValidationError::Invalid(errors)) => {
            let messages = errors
                .errors()
                .values()
                .flat_map(|messages| messages.iter().cloned())
                .collect::<Vec<_>>()
                .join("; ");
            Err(if messages.is_empty() {
                String::from("default value failed validation")
            } else {
                messages
            })
        }
        Err(ValidationError::Failed(error)) => Err(error.to_string()),
    }
}

/// Type-check a coerced default without Laravel rules.
pub fn type_check_default(field_type: &str, value: &Value) -> Result<(), String> {
    let ok = match field_type {
        "string" | "text" | "enum" | "relation" | "uuid" | "datetime" => value.is_string(),
        "number" | "timestamp" => value.is_number(),
        "boolean" => value.is_boolean(),
        "json" => !value.is_null(),
        _ => false,
    };

    if ok {
        Ok(())
    } else {
        Err(format!("default value is not valid for field type `{field_type}`"))
    }
}
