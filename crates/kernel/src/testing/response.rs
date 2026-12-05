//! [`TestResponse`](crate::testing::TestResponse) and its assertions.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::validation::{Document, ErrorDocument, ErrorSource, JsonApiError, ValidationErrors, field_to_pointer};

use super::json::{descend, difference, len_of, pretty, to_json};

/// Define one method per status code Charter's JSON:API errors actually use.
macro_rules! status_assertions {
    ($($(#[$meta:meta])* $name:ident => $status:literal;)*) => {
        $(
            $(#[$meta])*
            #[track_caller]
            pub fn $name(&self) -> &Self {
                self.assert_status($status)
            }
        )*
    };
}

/// A status code and JSON body a test can assert on, without starting the server.
#[must_use = "call an assertion, or the response is discarded"]
#[derive(Debug, Clone)]
pub struct TestResponse {
    status: u16,
    body: Value,
    headers: BTreeMap<String, String>,
}

impl TestResponse {
    /// Build a response from a status and any JSON-serializable body.
    pub fn new(status: u16, body: impl Serialize) -> Self {
        Self {
            status,
            body: to_json(body),
            headers: BTreeMap::new(),
        }
    }

    /// Build a response from a JSON:API success document.
    pub fn from_document<T: Serialize>(status: u16, document: &Document<T>) -> Self {
        Self::new(status, document)
    }

    /// Build a response from a JSON:API error document.
    pub fn from_errors(status: u16, document: &ErrorDocument) -> Self {
        Self::new(status, document)
    }

    /// Build a response from one JSON:API error object, wrapped in `errors`.
    pub fn from_error(status: u16, error: &JsonApiError) -> Self {
        Self::new(status, serde_json::json!({ "errors": [error] }))
    }

    /// Build the 422 document the HTTP adapter renders for `errors`.
    pub fn from_validation(errors: &ValidationErrors) -> Self {
        // Same titles and pointers as `charter_http::http::jsonapi::validation_errors_response`,
        // so a kernel test can render field failures without depending on the HTTP crate.
        let rendered = ErrorDocument {
            errors: errors
                .errors
                .iter()
                .map(|error| {
                    let pointer = if error.field.starts_with('/') {
                        error.field.clone()
                    } else {
                        field_to_pointer(&error.field)
                    };
                    JsonApiError {
                        status: "422".to_owned(),
                        code: error.code,
                        title: "Validation Error",
                        detail: error.message.clone(),
                        source: Some(ErrorSource {
                            pointer: Some(pointer),
                            parameter: None,
                        }),
                    }
                })
                .collect(),
        };
        Self::from_errors(422, &rendered)
    }

    /// Record `value` for `name`, replacing an earlier value of the same header.
    pub fn with_header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.insert(normalize_header(name.as_ref()), value.into());
        self
    }

    /// Record headers, keeping the last value when a name is repeated.
    pub fn with_headers<I, N, V>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = (N, V)>,
        N: AsRef<str>,
        V: Into<String>,
    {
        for (name, value) in headers {
            self.headers.insert(normalize_header(name.as_ref()), value.into());
        }
        self
    }

    /// The HTTP status code.
    pub const fn status(&self) -> u16 {
        self.status
    }

    /// The body as JSON. A non-JSON body is a string.
    pub const fn json(&self) -> &Value {
        &self.body
    }

    /// A header value, matched case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&normalize_header(name)).map(String::as_str)
    }

    /// Assert the status code.
    #[track_caller]
    pub fn assert_status(&self, expected: u16) -> &Self {
        if self.status != expected {
            fail(self, format!("expected status {expected}, got {}", self.status));
        }
        self
    }

    status_assertions! {
        /// Assert status `200`.
        assert_ok => 200;
        /// Assert status `201`.
        assert_created => 201;
        /// Assert status `202`.
        assert_accepted => 202;
        /// Assert status `400`.
        assert_bad_request => 400;
        /// Assert status `401`.
        assert_unauthorized => 401;
        /// Assert status `403`.
        assert_forbidden => 403;
        /// Assert status `404`.
        assert_not_found => 404;
        /// Assert status `405`.
        assert_method_not_allowed => 405;
        /// Assert status `409`.
        assert_conflict => 409;
        /// Assert status `415`.
        assert_unsupported_media_type => 415;
        /// Assert status `422`.
        assert_unprocessable => 422;
        /// Assert status `429`.
        assert_too_many_requests => 429;
        /// Assert status `500`.
        assert_internal_server_error => 500;
    }

    /// Assert status `204` and a JSON `null` body.
    #[track_caller]
    pub fn assert_no_content(&self) -> &Self {
        self.assert_status(204);
        if !self.body.is_null() {
            fail(self, "expected no content, but the body isn't empty");
        }
        self
    }

    /// Assert any `2xx` status.
    #[track_caller]
    pub fn assert_successful(&self) -> &Self {
        self.assert_status_class(200..300, "a successful status")
    }

    /// Assert any `4xx` status.
    #[track_caller]
    pub fn assert_client_error(&self) -> &Self {
        self.assert_status_class(400..500, "a client error")
    }

    /// Assert any `5xx` status.
    #[track_caller]
    pub fn assert_server_error(&self) -> &Self {
        self.assert_status_class(500..600, "a server error")
    }

    /// Assert a header's exact value.
    #[track_caller]
    pub fn assert_header(&self, name: &str, expected: &str) -> &Self {
        match self.header(name) {
            Some(actual) if actual == expected => self,
            Some(actual) => fail(
                self,
                format!("expected header `{name}` to be {expected:?}, but it's {actual:?}"),
            ),
            None => fail(
                self,
                format!("expected header `{name}` to be {expected:?}, but it's missing"),
            ),
        }
    }

    /// Assert that no value was recorded for `name`.
    #[track_caller]
    pub fn assert_header_missing(&self, name: &str) -> &Self {
        if let Some(actual) = self.header(name) {
            fail(
                self,
                format!("expected header `{name}` to be missing, but it's {actual:?}"),
            );
        }
        self
    }

    /// Assert the body contains `expected`, allowing extra keys and trailing array items.
    #[track_caller]
    pub fn assert_json(&self, expected: impl Serialize) -> &Self {
        self.assert_json_against(expected, false)
    }

    /// Assert the body is `expected`, with no extra keys or array items.
    #[track_caller]
    pub fn assert_exact_json(&self, expected: impl Serialize) -> &Self {
        self.assert_json_against(expected, true)
    }

    /// Assert how many keys or items the top-level array or object has.
    #[track_caller]
    pub fn assert_json_count(&self, count: usize) -> &Self {
        self.assert_json_count_at("", count)
    }

    /// Assert how many keys or items the array or object at `path` has.
    #[track_caller]
    pub fn assert_json_count_at(&self, path: &str, count: usize) -> &Self {
        let value = descend(&self.body, path);
        let length = value.and_then(len_of);
        if length == Some(count) {
            return self;
        }

        let target = if path.is_empty() {
            "the JSON response".to_owned()
        } else {
            format!("`{path}` of the JSON response")
        };
        let problem = value.map_or_else(
            || "it's missing".to_owned(),
            |value| length.map_or_else(|| format!("it's {value}"), |length| format!("it has {length}")),
        );
        fail(self, format!("expected {target} to have {count} items, but {problem}"))
    }

    /// Assert the value at a dot path such as `errors.0.code`.
    #[track_caller]
    pub fn assert_json_path(&self, path: &str, expected: impl Serialize) -> &Self {
        let expected = to_json(expected);
        let actual = descend(&self.body, path);
        if actual != Some(&expected) {
            let shown = actual.map_or_else(|| "missing".to_owned(), ToString::to_string);
            fail(self, format!("expected `{path}` to be {expected}, but it's {shown}"));
        }
        self
    }

    /// Assert the value at `path` deserializes as `T` and passes `check`.
    #[track_caller]
    pub fn assert_json_path_where<T: DeserializeOwned>(&self, path: &str, check: impl FnOnce(T) -> bool) -> &Self {
        let Some(value) = descend(&self.body, path) else {
            fail(self, format!("expected `{path}` to pass the check, but it's missing"));
        };
        let type_name = std::any::type_name::<T>();
        match serde_json::from_value::<T>(value.clone()) {
            Ok(read) => {
                if check(read) {
                    self
                } else {
                    fail(self, format!("expected `{path}` to pass the check, but it's {value}"))
                }
            }
            Err(error) => fail(
                self,
                format!("expected `{path}` to read as `{type_name}`, but it's {value}: {error}"),
            ),
        }
    }

    /// Assert `path` is absent. JSON `null` counts as present.
    #[track_caller]
    pub fn assert_json_missing_path(&self, path: &str) -> &Self {
        if descend(&self.body, path).is_some() {
            fail(self, format!("expected `{path}` to be missing"));
        }
        self
    }

    /// Assert each field has an error. An empty list requires at least one error.
    #[track_caller]
    pub fn assert_invalid(&self, fields: &[&str]) -> &Self {
        let errors = self.error_objects();
        if errors.is_empty() {
            fail(self, "expected validation errors");
        }
        for field in fields {
            if !errors.iter().any(|error| field_matches(error, field)) {
                fail(self, format!("expected a validation error for `{field}`"));
            }
        }
        self
    }

    /// Assert each field's `code` equals the text, or its `detail` contains it.
    #[track_caller]
    pub fn assert_invalid_messages(&self, expected: &[(&str, &str)]) -> &Self {
        let errors = self.error_objects();
        for (field, text) in expected {
            let found = errors
                .iter()
                .any(|error| field_matches(error, field) && message_matches(error, text));
            if !found {
                fail(
                    self,
                    format!("expected a validation error for `{field}` containing `{text}`"),
                );
            }
        }
        self
    }

    /// Assert none of `fields` has an error. An empty list requires no errors.
    #[track_caller]
    pub fn assert_valid(&self, fields: &[&str]) -> &Self {
        let errors = self.error_objects();
        let failed = if fields.is_empty() {
            errors.first().copied().map(error_label)
        } else {
            fields
                .iter()
                .copied()
                .find(|field| errors.iter().any(|error| field_matches(error, field)))
        };
        if let Some(field) = failed {
            fail(self, format!("unexpected validation errors for `{field}`"));
        }
        self
    }

    /// Assert some error object has this `code`.
    #[track_caller]
    pub fn assert_error_code(&self, code: &str) -> &Self {
        let found = self
            .error_objects()
            .iter()
            .any(|error| error.get("code").and_then(Value::as_str) == Some(code));
        if !found {
            fail(self, format!("expected an error code `{code}`"));
        }
        self
    }

    #[track_caller]
    fn assert_status_class(&self, class: std::ops::Range<u16>, expected: &str) -> &Self {
        if !class.contains(&self.status) {
            fail(self, format!("expected {expected}, got {}", self.status));
        }
        self
    }

    #[track_caller]
    fn assert_json_against(&self, expected: impl Serialize, exact: bool) -> &Self {
        let expected = to_json(expected);
        if let Some(difference) = difference(&self.body, &expected, "", exact) {
            let kind = if exact { "be exactly" } else { "contain" };
            fail(
                self,
                format!(
                    "expected the JSON response to {kind}:\n{}\n\nbut {difference}",
                    pretty(&expected)
                ),
            );
        }
        self
    }

    fn error_objects(&self) -> Vec<&Value> {
        self.body
            .get("errors")
            .and_then(Value::as_array)
            .map(|errors| errors.iter().collect())
            .unwrap_or_default()
    }
}

fn normalize_header(name: &str) -> String {
    name.to_ascii_lowercase()
}

// `email` matches `/data/attributes/email`, `/name` matches its last segment, and a
// query failure matches `source.parameter`.
fn field_matches(error: &Value, field: &str) -> bool {
    let pointer = error.pointer("/source/pointer").and_then(Value::as_str);
    let parameter = error.pointer("/source/parameter").and_then(Value::as_str);
    if pointer == Some(field) || parameter == Some(field) {
        return true;
    }
    let Some(pointer) = pointer else {
        return false;
    };
    pointer == field_to_pointer(field) || pointer.rsplit('/').next() == Some(field)
}

fn error_label(error: &Value) -> &str {
    error
        .pointer("/source/pointer")
        .and_then(Value::as_str)
        .or_else(|| error.get("code").and_then(Value::as_str))
        .unwrap_or("the body")
}

fn message_matches(error: &Value, text: &str) -> bool {
    let code = error.get("code").and_then(Value::as_str);
    let detail = error.get("detail").and_then(Value::as_str);
    code == Some(text) || detail.is_some_and(|detail| detail.contains(text))
}

#[track_caller]
fn fail(response: &TestResponse, message: impl std::fmt::Display) -> ! {
    panic!(
        "{message}\n\nstatus: {}\nheaders: {:?}\n{}",
        response.status,
        response.headers,
        pretty(&response.body)
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::TestResponse;
    use crate::validation::{Document, ErrorDocument, FieldError, JSONAPI_CONTENT_TYPE, ValidationErrors};

    #[test]
    fn partial_json_ignores_extra_keys_and_trailing_items() {
        TestResponse::new(
            200,
            json!({"data": [{"name": "Ada", "role": "admin"}, {"name": "Grace"}]}),
        )
        .assert_ok()
        .assert_successful()
        .assert_json_count(1)
        .assert_json(json!({"data": [{"name": "Ada"}]}))
        .assert_json_count_at("data", 2)
        .assert_json_path("data.0.role", "admin")
        .assert_json_missing_path("data.0.password")
        .assert_valid(&[]);
    }

    #[test]
    #[should_panic(expected = "it has `meta` too")]
    fn exact_json_rejects_extra_keys() {
        TestResponse::new(200, json!({"data": 1, "meta": {}})).assert_exact_json(json!({"data": 1}));
    }

    #[test]
    fn validation_errors_render_attribute_pointers() {
        let errors = ValidationErrors {
            errors: vec![FieldError {
                field: "email".to_owned(),
                code: "invalid_email",
                message: "must be a valid email address".to_owned(),
            }],
        };
        TestResponse::from_validation(&errors)
            .assert_unprocessable()
            .assert_client_error()
            .assert_invalid(&[])
            .assert_invalid(&["email"])
            .assert_invalid_messages(&[("email", "invalid_email"), ("email", "valid email")])
            .assert_error_code("invalid_email")
            .assert_valid(&["name"])
            .assert_json_path("errors.0.source.pointer", "/data/attributes/email")
            .assert_json_missing_path("errors.0.source.parameter")
            .assert_json_path_where("errors.0.detail", |detail: String| detail.contains("email"));
    }

    #[test]
    fn error_document_records_headers_case_insensitively() {
        let document = ErrorDocument::single(404, "not_found", "Not Found", "missing");
        TestResponse::from_errors(404, &document)
            .with_header("Content-Type", JSONAPI_CONTENT_TYPE)
            .assert_not_found()
            .assert_header("content-type", JSONAPI_CONTENT_TYPE)
            .assert_header_missing("set-cookie")
            .assert_error_code("not_found");
    }

    #[test]
    fn a_success_document_asserts_its_data() {
        let document = Document::new(json!({"type": "widgets", "id": "1"}));
        TestResponse::from_document(201, &document)
            .assert_created()
            .assert_json_path("data.type", "widgets")
            .assert_json_missing_path("meta");
    }

    #[test]
    fn an_empty_body_is_no_content_and_a_500_is_a_server_error() {
        TestResponse::new(204, json!(null)).assert_no_content();
        let error = ErrorDocument::single(
            500,
            "internal_error",
            "Internal Server Error",
            "an internal error occurred",
        );
        TestResponse::from_errors(500, &error)
            .assert_internal_server_error()
            .assert_server_error();
    }
}
