use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::Value;

/// JSON:API media type. Every response we emit carries this.
pub const JSONAPI_CONTENT_TYPE: &str = "application/vnd.api+json";

/// Top-level JSON:API success document — `{ data, meta?, included? }`.
///
/// `T` is whatever lives under `data`. Typical shapes:
/// - a single resource (`{ "type": "user", "id": "...", "attributes": ... }`)
/// - a collection (`[ ...resources ]`)
/// - `null` for endpoints that have no primary resource (`/sign-out`).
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
    pub const fn new(data: T) -> Self {
        Self {
            data,
            meta: None,
            included: None,
        }
    }

    #[must_use]
    pub fn with_meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    #[must_use]
    pub fn with_included(mut self, included: Vec<Value>) -> Self {
        self.included = Some(included);
        self
    }

    pub fn into_response_with(self, status: StatusCode) -> Response {
        let body = serde_json::to_vec(&self).unwrap_or_else(|_| b"{\"data\":null}".to_vec());
        let mut resp = Response::new(body.into());
        *resp.status_mut() = status;
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(JSONAPI_CONTENT_TYPE),
        );
        resp
    }
}

impl<T: Serialize> IntoResponse for Document<T> {
    fn into_response(self) -> Response {
        self.into_response_with(StatusCode::OK)
    }
}

/// Build a JSON:API resource object `{ type, id, attributes }`.
///
/// Pass any `Serialize` for `attributes` — typically the serde-serialized row
/// (e.g. `UserRow`) which already carries camelCase column names. `id` is
/// stringified per the spec.
#[allow(clippy::needless_pass_by_value)] // ergonomic: callers pass UUIDs/ints by value
pub fn resource(type_: &'static str, id: impl ToString, attributes: impl Serialize) -> Value {
    serde_json::json!({
        "type": type_,
        "id": id.to_string(),
        "attributes": attributes,
    })
}

/// One failed check tied to a specific input field.
///
/// The `field` value uses dotted/bracketed notation (`relations.resource`,
/// `enum_values[0]`); the `IntoResponse` impl converts it to a JSON Pointer
/// for the wire format.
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
        status: StatusCode,
        code: &'static str,
        title: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            errors: vec![JsonApiError {
                status: status.as_u16().to_string(),
                code,
                title,
                detail: detail.into(),
                source: None,
            }],
        }
    }

    pub fn into_response_with(self, status: StatusCode) -> Response {
        let body = serde_json::to_vec(&self).unwrap_or_else(|_| b"{\"errors\":[]}".to_vec());
        let mut resp = Response::new(body.into());
        *resp.status_mut() = status;
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(JSONAPI_CONTENT_TYPE),
        );
        resp
    }
}

impl IntoResponse for ValidationErrors {
    fn into_response(self) -> Response {
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        let errors = self
            .errors
            .into_iter()
            .map(|e| JsonApiError {
                status: status.as_u16().to_string(),
                code: e.code,
                title: "Validation Error",
                detail: e.message,
                source: Some(ErrorSource {
                    pointer: Some(field_to_pointer(&e.field)),
                    parameter: None,
                }),
            })
            .collect();
        ErrorDocument { errors }.into_response_with(status)
    }
}

/// Convert a dotted/bracketed field path (`relations.resource`,
/// `enum_values[0]`) into a JSON Pointer rooted at the request resource's
/// attributes (`/data/attributes/relations/resource`,
/// `/data/attributes/enum_values/0`). Per RFC 6901, embedded `~` and `/`
/// inside a segment are escaped to `~0` and `~1`.
pub(crate) fn field_to_pointer(field: &str) -> String {
    let mut out = String::from("/data/attributes");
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
    let mut chars = field.chars();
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
    use super::field_to_pointer;

    #[test]
    fn plain_field() {
        assert_eq!(field_to_pointer("name"), "/data/attributes/name");
    }

    #[test]
    fn dotted_field() {
        assert_eq!(
            field_to_pointer("relations.resource"),
            "/data/attributes/relations/resource"
        );
    }

    #[test]
    fn array_index() {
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
