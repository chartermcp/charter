//! Coerce a CSV string cell into a typed `serde_json::Value` for a given
//! resource field, mirroring the live POST handler's field-value validation
//! so an imported row matches a hand-crafted POST.

use serde_json::Value;
use uuid::Uuid;

/// Outcome of trying to interpret a raw CSV cell for a field of a given type.
#[derive(Debug, Clone)]
pub(crate) enum Coerced {
    /// The cell parsed successfully.
    Value(Value),
    /// The cell was empty / whitespace-only. Caller decides whether that
    /// means `null` (optional field) or "required" (required field).
    Empty,
    /// The cell did not parse against the declared field type.
    /// `(code, expected_description)` is suitable for a JSON:API error.
    Invalid {
        code: &'static str,
        expected: &'static str,
    },
}

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;
/// Cell-length precheck before parsing, so a hostile cell can't force a large
/// parse before we've even looked at it. Matches `TEXT_MAX`: a JSON document
/// pasted into a cell shouldn't be allowed to outgrow the largest text field.
const JSON_MAX: usize = 65_536;
/// Nesting depth cap on the parsed value. Generous for real config/metadata
/// documents, but bounds the walk below and rejects pathological "array of
/// array of array..." payloads; also comfortably under `serde_json`'s own
/// default parser recursion limit (128), so extreme nesting is already
/// refused by the parser itself before this check would ever see it.
const JSON_MAX_DEPTH: usize = 32;

/// Try to interpret `cell` for a field of type `field_type`. `enum_values` is
/// the field's `enum_values` JSONB (`Some(arr)` only for `field_type == "enum"`).
pub(crate) fn coerce(cell: &str, field_type: &str, enum_values: Option<&Value>) -> Coerced {
    if cell.trim().is_empty() {
        return Coerced::Empty;
    }

    match field_type {
        "string" => {
            if cell.chars().count() > STRING_MAX {
                Coerced::Invalid {
                    code: "max_length",
                    expected: "string up to 255 chars",
                }
            } else {
                Coerced::Value(Value::String(cell.to_owned()))
            }
        }
        "text" => {
            if cell.chars().count() > TEXT_MAX {
                Coerced::Invalid {
                    code: "max_length",
                    expected: "text up to 65536 chars",
                }
            } else {
                Coerced::Value(Value::String(cell.to_owned()))
            }
        }
        "number" => cell.trim().parse::<f64>().map_or(
            Coerced::Invalid {
                code: "invalid_type",
                expected: "number",
            },
            |n| {
                serde_json::Number::from_f64(n).map_or(
                    Coerced::Invalid {
                        code: "invalid_type",
                        expected: "number",
                    },
                    |num| Coerced::Value(Value::Number(num)),
                )
            },
        ),
        "boolean" => match cell.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "y" | "t" => Coerced::Value(Value::Bool(true)),
            "false" | "0" | "no" | "n" | "f" => Coerced::Value(Value::Bool(false)),
            _ => Coerced::Invalid {
                code: "invalid_type",
                expected: "boolean (true/false/1/0/yes/no)",
            },
        },
        // `datetime` / `timestamp` go in as strings — the resource layer
        // stores them in JSONB and the consumer parses on read. Mirrors the
        // live POST handler.
        "datetime" | "timestamp" => Coerced::Value(Value::String(cell.trim().to_owned())),
        "uuid" | "relation" => match Uuid::parse_str(cell.trim()) {
            Ok(_) => Coerced::Value(Value::String(cell.trim().to_owned())),
            Err(_) => Coerced::Invalid {
                code: "invalid_uuid",
                expected: "UUID string",
            },
        },
        "enum" => {
            let allowed: Vec<&str> = enum_values
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if allowed.contains(&cell) {
                Coerced::Value(Value::String(cell.to_owned()))
            } else {
                Coerced::Invalid {
                    code: "one_of",
                    expected: "one of the declared enum values",
                }
            }
        }
        // `json` accepts a JSON document literal in the cell.
        "json" => {
            if cell.chars().count() > JSON_MAX {
                Coerced::Invalid {
                    code: "max_length",
                    expected: "JSON document up to 65536 chars",
                }
            } else {
                match serde_json::from_str::<Value>(cell) {
                    Ok(value) if exceeds_max_depth(&value) => Coerced::Invalid {
                        code: "max_depth",
                        expected: "JSON document nested no deeper than 32 levels",
                    },
                    Ok(value) => Coerced::Value(value),
                    Err(_) => Coerced::Invalid {
                        code: "invalid_type",
                        expected: "JSON document",
                    },
                }
            }
        }
        // Unknown / unsupported types pass through as raw strings. The live
        // POST handler does the same; resource authors who declare an
        // unsupported type get a permissive default rather than a crash.
        _ => Coerced::Value(Value::String(cell.to_owned())),
    }
}

/// True if any value in `value`'s tree sits deeper than `JSON_MAX_DEPTH`.
/// Walks with an explicit stack rather than recursing: nesting depth here is
/// attacker-controlled (an imported CSV cell), and a recursive walker would
/// turn that into a stack-overflow risk instead of a clean rejection.
fn exceeds_max_depth(value: &Value) -> bool {
    let mut stack = vec![(value, 1usize)];
    while let Some((current, depth)) = stack.pop() {
        if depth > JSON_MAX_DEPTH {
            return true;
        }
        match current {
            Value::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|item| (item, depth + 1))),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{Coerced, JSON_MAX, JSON_MAX_DEPTH, coerce};
    use serde_json::{Value, json};

    fn is_value(c: &Coerced, expected: &Value) -> bool {
        matches!(c, Coerced::Value(v) if v == expected)
    }

    fn is_invalid(c: &Coerced) -> bool {
        matches!(c, Coerced::Invalid { .. })
    }

    #[test]
    fn empty_cell_is_empty() {
        assert!(matches!(coerce("", "string", None), Coerced::Empty));
        assert!(matches!(coerce("   ", "number", None), Coerced::Empty));
    }

    #[test]
    fn string_passes_through() {
        assert!(is_value(&coerce("hi", "string", None), &json!("hi")));
    }

    #[test]
    fn string_max_length() {
        let long = "a".repeat(256);
        assert!(is_invalid(&coerce(&long, "string", None)));
    }

    #[test]
    fn number_parses_int_and_float() {
        assert!(is_value(&coerce("42", "number", None), &json!(42.0)));
        assert!(is_value(&coerce("3.5", "number", None), &json!(3.5)));
        assert!(is_invalid(&coerce("thirty", "number", None)));
    }

    #[test]
    fn boolean_variants() {
        for v in ["true", "1", "yes", "Y", "T"] {
            assert!(is_value(&coerce(v, "boolean", None), &json!(true)));
        }
        for v in ["false", "0", "NO", "n", "F"] {
            assert!(is_value(&coerce(v, "boolean", None), &json!(false)));
        }
        assert!(is_invalid(&coerce("maybe", "boolean", None)));
    }

    #[test]
    fn uuid_validates() {
        let ok = "550e8400-e29b-41d4-a716-446655440000";
        assert!(is_value(&coerce(ok, "uuid", None), &json!(ok)));
        assert!(is_invalid(&coerce("not-a-uuid", "uuid", None)));
    }

    #[test]
    fn enum_membership() {
        let values = json!(["draft", "published"]);
        assert!(is_value(
            &coerce("draft", "enum", Some(&values)),
            &json!("draft")
        ));
        assert!(is_invalid(&coerce("archived", "enum", Some(&values))));
    }

    #[test]
    fn json_parses_literal() {
        assert!(is_value(
            &coerce(r#"{"k":1}"#, "json", None),
            &json!({"k": 1})
        ));
        assert!(is_invalid(&coerce("not json", "json", None)));
    }

    #[test]
    fn rejects_oversized_json_cell() {
        // Valid JSON, but the cell itself is over the length cap.
        let huge = format!(r#"["{}"]"#, "a".repeat(JSON_MAX));
        assert!(is_invalid(&coerce(&huge, "json", None)));
    }

    #[test]
    fn rejects_deeply_nested_json_cell() {
        let mut nested = "0".to_owned();
        for _ in 0..=JSON_MAX_DEPTH {
            nested = format!("[{nested}]");
        }
        assert!(is_invalid(&coerce(&nested, "json", None)));
    }

    #[test]
    fn accepts_json_within_the_depth_cap() {
        let mut nested = "0".to_owned();
        for _ in 0..JSON_MAX_DEPTH - 1 {
            nested = format!("[{nested}]");
        }
        assert!(!is_invalid(&coerce(&nested, "json", None)));
    }
}
