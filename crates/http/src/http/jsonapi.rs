//! HTTP adapters for kernel JSON:API documents and validation errors.
//!
//! Keeps Axum/`IntoResponse` out of `kernel` while preserving the call-site
//! helpers handlers already use (`into_response_with`, `Valid` / `Parsed`).

use axum::body::Bytes;
use axum::extract::FromRequest;
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kernel::validation::{
    Document, ErrorDocument, ErrorSource, JSONAPI_CONTENT_TYPE, JsonApiError, ParamError, Validate, ValidationErrors,
    field_to_pointer, path_to_pointer,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::error::Category;

/// Build a JSON:API success or error `Response` with the right content type.
pub(crate) trait JsonApiRespond: Sized {
    fn into_response_with(self, status: StatusCode) -> Response;
}

impl<T: Serialize> JsonApiRespond for Document<T> {
    fn into_response_with(self, status: StatusCode) -> Response {
        let body = serde_json::to_vec(&self).unwrap_or_else(|_| b"{\"data\":null}".to_vec());
        jsonapi_bytes(status, body)
    }
}

impl JsonApiRespond for ErrorDocument {
    fn into_response_with(self, status: StatusCode) -> Response {
        let body = serde_json::to_vec(&self).unwrap_or_else(|_| b"{\"errors\":[]}".to_vec());
        jsonapi_bytes(status, body)
    }
}

/// Map domain validation failures to a 422 JSON:API document.
///
/// Field names are treated as paths under `/data/attributes/...` (resource
/// documents). For flat `/api/auth/*` bodies, use
/// [`auth_validation_errors_response`] instead.
#[must_use]
pub(crate) fn validation_errors_response(errors: ValidationErrors) -> Response {
    validation_errors_response_with(errors, field_to_pointer)
}

/// Map auth validation failures to a 422 JSON:API document whose
/// `source.pointer` matches the flat request body (`/email`, `/password`,
/// `/name`), not a JSON:API attributes path.
#[must_use]
pub(crate) fn auth_validation_errors_response(errors: ValidationErrors) -> Response {
    validation_errors_response_with(errors, |field| {
        let pointer = path_to_pointer(field);
        if pointer.is_empty() { "/".to_owned() } else { pointer }
    })
}

fn validation_errors_response_with(errors: ValidationErrors, pointer_for: impl Fn(&str) -> String) -> Response {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let errors = errors
        .errors
        .into_iter()
        .map(|e| {
            let pointer = if e.field.starts_with('/') {
                e.field
            } else {
                pointer_for(&e.field)
            };
            JsonApiError {
                status: status.as_u16().to_string(),
                code: e.code,
                title: "Validation Error",
                detail: e.message,
                source: Some(ErrorSource {
                    pointer: Some(pointer),
                    parameter: None,
                }),
            }
        })
        .collect();
    ErrorDocument { errors }.into_response_with(status)
}

/// Build a 400 document from query-parameter errors.
#[must_use]
#[allow(dead_code)] // available for query-parameter error mapping
pub(crate) fn param_errors_response(errors: Vec<ParamError>) -> Response {
    ErrorDocument::from_param_errors(errors).into_response_with(StatusCode::BAD_REQUEST)
}

fn jsonapi_bytes(status: StatusCode, body: Vec<u8>) -> Response {
    let mut resp = Response::new(body.into());
    *resp.status_mut() = status;
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(JSONAPI_CONTENT_TYPE));
    resp
}

/// Axum extractor for a validated JSON body: checks `Content-Type`,
/// deserializes into `T`, then runs `T::validate()`.
pub(crate) struct Valid<T>(pub T);

impl<S, T> FromRequest<S> for Valid<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate,
{
    type Rejection = Response;

    async fn from_request(req: Request<axum::body::Body>, state: &S) -> Result<Self, Self::Rejection> {
        let value: T = parse_json_body(req, state).await?;
        value.validate().map_err(validation_errors_response)?;
        Ok(Self(value))
    }
}

/// Axum extractor for a JSON body that is parsed but never validated here.
pub(crate) struct Parsed<T>(pub T);

impl<S, T> FromRequest<S> for Parsed<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(req: Request<axum::body::Body>, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parse_json_body(req, state).await?))
    }
}

#[allow(clippy::result_large_err)]
async fn parse_json_body<S, T>(req: Request<axum::body::Body>, state: &S) -> Result<T, Response>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    if !content_type_is_json(req.headers()) {
        return Err(ErrorDocument::single(
            StatusCode::UNSUPPORTED_MEDIA_TYPE.as_u16(),
            "unsupported_media_type",
            "Unsupported Media Type",
            "Content-Type must be application/json or application/vnd.api+json",
        )
        .into_response_with(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }

    let bytes = Bytes::from_request(req, state)
        .await
        .map_err(IntoResponse::into_response)?;

    if bytes.is_empty() {
        return Err(ErrorDocument::single(
            StatusCode::BAD_REQUEST.as_u16(),
            "invalid_json",
            "Invalid JSON",
            "Request body is empty",
        )
        .into_response_with(StatusCode::BAD_REQUEST));
    }

    let de = &mut serde_json::Deserializer::from_slice(&bytes);
    serde_path_to_error::deserialize(de).map_err(|err| deserialize_error_response(&err))
}

fn deserialize_error_response(err: &serde_path_to_error::Error<serde_json::Error>) -> Response {
    let path = err.path().to_string();
    let inner = err.inner();
    let category = inner.classify();
    let raw_message = inner.to_string();
    let message = strip_position(&raw_message);

    match category {
        Category::Syntax | Category::Eof | Category::Io => ErrorDocument::single(
            StatusCode::BAD_REQUEST.as_u16(),
            "invalid_json",
            "Invalid JSON",
            format!("Request body is not valid JSON: {raw_message}"),
        )
        .into_response_with(StatusCode::BAD_REQUEST),
        Category::Data => {
            let (code, pointer, detail) = classify_data_error(&path, message);
            ErrorDocument {
                errors: vec![JsonApiError {
                    status: StatusCode::UNPROCESSABLE_ENTITY.as_u16().to_string(),
                    code,
                    title: "Validation Error",
                    detail,
                    source: Some(ErrorSource {
                        pointer: Some(pointer),
                        parameter: None,
                    }),
                }],
            }
            .into_response_with(StatusCode::UNPROCESSABLE_ENTITY)
        }
    }
}

fn strip_position(message: &str) -> &str {
    message.split_once(" at line ").map_or(message, |(before, _)| before)
}

fn parse_missing_field(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("missing field `")?;
    rest.split('`').next()
}

fn classify_data_error(path: &str, message: &str) -> (&'static str, String, String) {
    let base_pointer = path_to_pointer(path);
    if let Some(field) = parse_missing_field(message) {
        let pointer = if base_pointer.is_empty() {
            format!("/{}", escape_pointer_segment(field))
        } else {
            format!("{base_pointer}/{}", escape_pointer_segment(field))
        };
        return ("missing_field", pointer, format!("missing required field `{field}`"));
    }
    if message.starts_with("invalid type:") {
        let pointer = if base_pointer.is_empty() {
            "/".to_owned()
        } else {
            base_pointer
        };
        return ("invalid_type", pointer, message.to_owned());
    }
    if message.starts_with("duplicate field `") {
        let pointer = if base_pointer.is_empty() {
            "/".to_owned()
        } else {
            base_pointer
        };
        return ("duplicate_field", pointer, message.to_owned());
    }
    let pointer = if base_pointer.is_empty() {
        "/".to_owned()
    } else {
        base_pointer
    };
    ("invalid_value", pointer, message.to_owned())
}

fn escape_pointer_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for c in segment.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

fn content_type_is_json(headers: &axum::http::HeaderMap) -> bool {
    let Some(ct) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let Ok(s) = ct.to_str() else {
        return false;
    };
    let mime = s.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/json") || mime.eq_ignore_ascii_case("application/vnd.api+json")
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, header};
    use kernel::validation::{FieldError, JSONAPI_CONTENT_TYPE, Validate, ValidationErrors};
    use serde::Deserialize;

    use super::{Parsed, Valid};
    use crate::testing::{TestResponse, from_response};

    #[derive(Debug, Deserialize)]
    struct Thing {
        name: String,
    }

    impl Validate for Thing {
        fn validate(&self) -> Result<(), ValidationErrors> {
            Err(ValidationErrors {
                errors: vec![FieldError {
                    field: "name".to_owned(),
                    code: "always_fails",
                    message: "this type always fails validation".to_owned(),
                }],
            })
        }
    }

    fn request(content_type: Option<&str>, body: &'static str) -> Request<Body> {
        let mut builder = Request::builder().method("POST").uri("/");
        if let Some(ct) = content_type {
            builder = builder.header(header::CONTENT_TYPE, ct);
        }
        builder.body(Body::from(body)).unwrap()
    }

    fn expect_rejection<T>(result: Result<T, axum::response::Response>) -> axum::response::Response {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(response) => response,
        }
    }

    #[tokio::test]
    async fn parsed_deserializes_and_skips_validation() {
        let req = request(Some("application/json"), r#"{"name":"ok"}"#);
        let Parsed(value) = Parsed::<Thing>::from_request(req, &()).await.unwrap();
        assert_eq!(value.name, "ok");
    }

    #[tokio::test]
    async fn valid_still_runs_validation_on_the_same_body() {
        let req = request(Some("application/json"), r#"{"name":"ok"}"#);
        let err = expect_rejection(Valid::<Thing>::from_request(req, &()).await);
        let response = from_response(err).await.unwrap();
        let expected = TestResponse::from_validation(&ValidationErrors {
            errors: vec![FieldError {
                field: "name".to_owned(),
                code: "always_fails",
                message: "this type always fails validation".to_owned(),
            }],
        });
        response
            .assert_unprocessable()
            .assert_exact_json(expected.json())
            .assert_invalid(&["name"])
            .assert_error_code("always_fails")
            .assert_header("content-type", JSONAPI_CONTENT_TYPE);
    }

    #[tokio::test]
    async fn parsed_rejects_wrong_content_type() {
        let req = request(Some("text/plain"), r#"{"name":"ok"}"#);
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_unsupported_media_type()
            .assert_error_code("unsupported_media_type")
            .assert_header("content-type", JSONAPI_CONTENT_TYPE);
    }

    #[tokio::test]
    async fn parsed_rejects_empty_body() {
        let req = request(Some("application/json"), "");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_bad_request()
            .assert_error_code("invalid_json")
            .assert_header_missing("set-cookie");
    }

    #[tokio::test]
    async fn parsed_rejects_malformed_json() {
        let req = request(Some("application/json"), "{not json");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_bad_request()
            .assert_error_code("invalid_json")
            .assert_json_missing_path("errors.0.source");
    }

    #[tokio::test]
    async fn parsed_rejects_missing_required_field() {
        let req = request(Some("application/json"), "{}");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_invalid(&["name"])
            .assert_error_code("missing_field")
            .assert_json_path("errors.0.source.pointer", "/name");
    }

    #[tokio::test]
    async fn validation_errors_use_jsonapi_attribute_pointers() {
        use kernel::validation::FieldError;

        use super::validation_errors_response;

        let response = validation_errors_response(ValidationErrors {
            errors: vec![FieldError {
                field: "email".to_owned(),
                code: "invalid_email",
                message: "must be a valid email address".to_owned(),
            }],
        });
        from_response(response)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_json_path("errors.0.source.pointer", "/data/attributes/email");
    }

    #[tokio::test]
    async fn auth_validation_errors_use_flat_body_pointers() {
        use kernel::validation::FieldError;

        use super::auth_validation_errors_response;

        let response = auth_validation_errors_response(ValidationErrors {
            errors: vec![
                FieldError {
                    field: "email".to_owned(),
                    code: "invalid_email",
                    message: "must be a valid email address".to_owned(),
                },
                FieldError {
                    field: "password".to_owned(),
                    code: "min_length",
                    message: "must be at least 12 characters".to_owned(),
                },
            ],
        });
        from_response(response)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_json_path("errors.0.source.pointer", "/email")
            .assert_json_path("errors.1.source.pointer", "/password");
    }
}
