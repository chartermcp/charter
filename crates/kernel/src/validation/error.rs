//! JSON:API document and validation error types (no HTTP framework deps).
//!
//! Status codes are plain `u16` so delivery adapters map them to Axum/CLI/MCP.

use serde::Serialize;
use serde_json::Value;

/// JSON:API media type. Every response we emit carries this.
pub const JSONAPI_CONTENT_TYPE: &str = "application/vnd.api+json";

/// Top-level JSON:API success document — `{ data, meta?, included? }`.
/// `T` is whatever lives under `data`: a resource, a collection, or `null`.
#[derive(Debug, Serialize)]
pub struct Document<T>
where
    T: Serialize,
{
    pub data: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub included: Option<Vec<Value>>,
}

impl<T: Serialize> Document<T> {
    /// Build a document with just `data`; `meta` and `included` are left unset.
    pub const fn new(data: T) -> Self {
        Self {
            data,
            meta: None,
            included: None,
        }
    }

    /// Attach a top-level `meta` object.
    #[must_use]
    pub fn with_meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    /// Attach top-level `included` resources.
    #[must_use]
    pub fn with_included(mut self, included: Vec<Value>) -> Self {
        self.included = Some(included);
        self
    }
}

/// Build a JSON:API resource object `{ type, id, attributes }`. `id` is
/// stringified per the spec.
#[expect(clippy::needless_pass_by_value)] // ergonomic: callers pass UUIDs/ints by value
pub fn resource(type_: &'static str, id: impl ToString, attributes: impl Serialize) -> Value {
    serde_json::json!({
        "type": type_,
        "id": id.to_string(),
        "attributes": attributes,
    })
}

/// One failed check tied to a specific input field.
///
/// `field` is normally dotted/bracketed notation relative to the resource's
/// attributes (`relations.resource`, `enum_values[0]`); a value already
/// starting with `/` is used verbatim as the JSON Pointer.
#[derive(Debug, Clone)]
pub struct FieldError {
    pub field: String,
    pub code: &'static str,
    pub message: String,
}

/// Aggregated validation result returned when the body parsed cleanly but
/// failed one or more rules.
#[derive(Debug, Clone, thiserror::Error)]
#[error("validation failed: {} error(s)", errors.len())]
pub struct ValidationErrors {
    pub errors: Vec<FieldError>,
}

/// One failed check tied to a query parameter (rendered with
/// `source.parameter` instead of `source.pointer`).
#[derive(Debug, Clone)]
pub struct ParamError {
    pub parameter: String,
    pub code: &'static str,
    pub detail: String,
}

/// JSON:API error object (one entry under top-level `errors`).
#[derive(Debug, Serialize)]
pub struct JsonApiError {
    pub status: String,
    pub code: &'static str,
    pub title: &'static str,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ErrorSource>,
}

#[derive(Debug, Serialize)]
pub struct ErrorSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
}

/// Top-level error document: `{"errors": [...]}`.
#[derive(Debug, Serialize)]
pub struct ErrorDocument {
    pub errors: Vec<JsonApiError>,
}

impl ErrorDocument {
    pub fn single(
        status: u16,
        code: &'static str,
        title: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            errors: vec![JsonApiError {
                status: status.to_string(),
                code,
                title,
                detail: detail.into(),
                source: None,
            }],
        }
    }

    /// Build a 400 document from a list of query-parameter errors.
    pub fn from_param_errors(errors: Vec<ParamError>) -> Self {
        let status_str = "400".to_owned();
        let errors = errors
            .into_iter()
            .map(|e| JsonApiError {
                status: status_str.clone(),
                code: e.code,
                title: "Bad Request",
                detail: e.detail,
                source: Some(ErrorSource {
                    pointer: None,
                    parameter: Some(e.parameter),
                }),
            })
            .collect();
        Self { errors }
    }
}

/// Convert a dotted/bracketed field path into a JSON Pointer under attributes.
///
/// Examples: `relations.resource` → `/data/attributes/relations/resource`,
/// `enum_values[0]` → `/data/attributes/enum_values/0`.
#[must_use]
pub fn field_to_pointer(field: &str) -> String {
    let suffix = path_to_pointer(field);
    if suffix.is_empty() {
        "/data/attributes".to_owned()
    } else {
        format!("/data/attributes{suffix}")
    }
}

/// Convert a dotted/bracketed path into a JSON Pointer (RFC 6901).
///
/// Returns `""` for an empty/root path. Escapes `~` and `/`.
#[must_use]
pub fn path_to_pointer(path: &str) -> String {
    if path.is_empty() || path == "." {
        return String::new();
    }
    let mut out = String::new();
    let mut current = String::new();
    let flush = |buf: &mut String, out: &mut String| {
        if !buf.is_empty() {
            out.push('/');
            for c in buf.chars() {
                match c {
                    '~' => out.push_str("~0"),
                    '/' => out.push_str("~1"),
                    other => out.push(other),
                }
            }
            buf.clear();
        }
    };
    let mut chars = path.chars();
    while let Some(c) = chars.next() {
        match c {
            '.' => flush(&mut current, &mut out),
            '[' => {
                flush(&mut current, &mut out);
                for cc in chars.by_ref() {
                    if cc == ']' {
                        break;
                    }
                    current.push(cc);
                }
                flush(&mut current, &mut out);
            }
            other => current.push(other),
        }
    }
    flush(&mut current, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::{field_to_pointer, path_to_pointer};

    #[test]
    fn field_to_pointer_converts_a_plain_field_to_an_attributes_pointer() {
        assert_eq!(field_to_pointer("name"), "/data/attributes/name");
    }

    #[test]
    fn path_to_pointer_root_is_empty() {
        assert_eq!(path_to_pointer(""), "");
        assert_eq!(path_to_pointer("."), "");
    }

    #[test]
    fn path_to_pointer_envelope_paths() {
        assert_eq!(path_to_pointer("data"), "/data");
        assert_eq!(path_to_pointer("data.type"), "/data/type");
        assert_eq!(
            path_to_pointer("data.attributes.title"),
            "/data/attributes/title"
        );
        assert_eq!(path_to_pointer("tags[0]"), "/tags/0");
    }

    #[test]
    fn field_to_pointer_converts_a_dotted_path_to_nested_segments() {
        assert_eq!(
            field_to_pointer("relations.resource"),
            "/data/attributes/relations/resource"
        );
    }

    #[test]
    fn field_to_pointer_converts_a_bracketed_index_to_a_numeric_segment() {
        assert_eq!(
            field_to_pointer("enum_values[0]"),
            "/data/attributes/enum_values/0"
        );
    }

    #[test]
    fn nested_array() {
        assert_eq!(
            field_to_pointer("validations[2].rule"),
            "/data/attributes/validations/2/rule"
        );
    }

    #[test]
    fn escapes_special_chars() {
        assert_eq!(field_to_pointer("a/b"), "/data/attributes/a~1b");
        assert_eq!(field_to_pointer("a~b"), "/data/attributes/a~0b");
    }
}
