//! Type-shape and declared-rule checks for one JSON field value.
//!
//! Shared by registry writes and CSV import so a rule declared once cannot
//! mean two different things. No database types.

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::types::FieldType;
use crate::validation::Validator;
use crate::validation::rules::{self, max_length, one_of, required_str};

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// Canonical name for a validation `rule` key, including documented aliases.
#[must_use]
pub fn canonicalize_rule(name: &str) -> Option<&'static str> {
    Some(match name {
        "minLength" | "min_length" => "minLength",
        "maxLength" | "max_length" => "maxLength",
        "integer" => "integer",
        "min" | "minValue" | "min_value" => "min",
        "max" | "maxValue" | "max_value" => "max",
        "pattern" | "regex" => "pattern",
        _ => return None,
    })
}

/// Type-shape + declared-rule checks for one named value.
#[expect(clippy::too_many_arguments)] // one argument per field attribute the caller already has
pub fn validate_named_value(
    v: &mut Validator,
    name: &str,
    field_type: &str,
    required: bool,
    enum_values: Option<&Value>,
    validations: Option<&Value>,
    value: &Value,
) {
    match FieldType::parse(field_type) {
        Some(FieldType::String) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if required && let Err((code, msg)) = required_str(s) {
                v.push(name, code, msg);
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Text) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if required && let Err((code, msg)) = required_str(s) {
                v.push(name, code, msg);
            }
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Number) if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        Some(FieldType::Boolean) if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        Some(FieldType::Datetime | FieldType::Timestamp) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
                return;
            };
            if !is_iso8601(s) {
                v.push(name, "invalid_datetime", "must be an ISO 8601 datetime string");
            }
        }
        Some(FieldType::Uuid | FieldType::Relation) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        Some(FieldType::Enum) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = enum_values
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Number | FieldType::Boolean | FieldType::Json) | None => {}
    }
    apply_declared_validations(v, name, validations, value);
}

fn is_iso8601(s: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(s).is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").is_ok()
        || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// Run the `validations[]` rules declared on a field.
pub fn apply_declared_validations(v: &mut Validator, name: &str, validations: Option<&Value>, value: &Value) {
    let Some(arr) = validations.and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(raw_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        let Some(rule_name) = canonicalize_rule(raw_name) else {
            v.push(name, "invalid_rule", format!("unknown validation rule `{raw_name}`"));
            continue;
        };
        match rule_name {
            "minLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(min) = rule_usize(obj) else {
                    v.push(name, "invalid_rule", "`minLength` needs a non-negative integer `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min_length(s, min) {
                    v.push(name, code, msg);
                }
            }
            "maxLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(max) = rule_usize(obj) else {
                    v.push(name, "invalid_rule", "`maxLength` needs a non-negative integer `value`");
                    continue;
                };
                if let Err((code, msg)) = max_length(s, max) {
                    v.push(name, code, msg);
                }
            }
            "integer" => {
                let Some(n) = value.as_f64() else { continue };
                if let Err((code, msg)) = rules::integer(n) {
                    v.push(name, code, msg);
                }
            }
            "min" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`min` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "max" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`max` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::max(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "pattern" => {
                let Some(s) = value.as_str() else { continue };
                let Some(pat) = obj
                    .get("pattern")
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("value").and_then(Value::as_str))
                else {
                    v.push(name, "invalid_rule", "`pattern` needs a string `pattern` or `value`");
                    continue;
                };
                let flags = obj.get("flags").and_then(Value::as_str);
                if let Err((code, msg)) = rules::pattern_with_flags(s, pat, flags) {
                    v.push(name, code, msg);
                }
            }
            other => {
                v.push(name, "invalid_rule", format!("unknown validation rule `{other}`"));
            }
        }
    }
}

fn rule_usize(obj: &Map<String, Value>) -> Option<usize> {
    let n = obj.get("value")?.as_u64()?;
    usize::try_from(n).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::validate_named_value;
    use crate::testing::TestResponse;
    use crate::validation::Validator;

    #[test]
    fn enum_outside_the_list_is_invalid_value() {
        let mut validator = Validator::new();
        validate_named_value(
            &mut validator,
            "status",
            "enum",
            true,
            Some(&json!(["open", "closed"])),
            None,
            &json!("nope"),
        );
        let err = validator.finish().expect_err("invalid enum");
        TestResponse::from_validation(&err)
            .assert_unprocessable()
            .assert_invalid(&["status"])
            .assert_error_code("invalid_value")
            .assert_json_path("errors.0.source.pointer", "/data/attributes/status");
    }

    #[test]
    fn blank_required_string_is_required() {
        let mut validator = Validator::new();
        validate_named_value(&mut validator, "title", "string", true, None, None, &json!("  "));
        let err = validator.finish().expect_err("blank string");
        TestResponse::from_validation(&err)
            .assert_unprocessable()
            .assert_invalid(&["title"])
            .assert_error_code("required")
            .assert_valid(&["status"]);
    }
}
