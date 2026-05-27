use axum::body::Bytes;
use axum::extract::FromRequest;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::error::Category;

use crate::error::{ErrorDocument, ErrorSource, JsonApiError, path_to_pointer};
use crate::{Validate, ValidationErrors};

/// Axum extractor for a validated JSON body.
///
/// Pipeline:
///   1. Verify `Content-Type` is JSON (`application/json` or
///      `application/vnd.api+json`).
///   2. Read the body and deserialize into `T` via `serde_json`. Unknown
///      fields are silently dropped — only declared keys reach the handler.
///   3. Map any deserialization error to a precise `invalid_json` JSON:API
///      error that points at the offending JSON path.
///   4. Run `T::validate()` and surface the structured failures.
pub struct Valid<T>(pub T);

impl<S, T> FromRequest<S> for Valid<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate,
{
    type Rejection = Response;

    async fn from_request(
        req: Request<axum::body::Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        if !content_type_is_json(req.headers()) {
            return Err(ErrorDocument::single(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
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
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "Invalid JSON",
                "Request body is empty",
            )
            .into_response_with(StatusCode::BAD_REQUEST));
        }

        let de = &mut serde_json::Deserializer::from_slice(&bytes);
        let value: T =
            serde_path_to_error::deserialize(de).map_err(|err| deserialize_error_response(&err))?;

        value.validate().map_err(ValidationErrors::into_response)?;
        Ok(Self(value))
    }
}

/// Map a `serde_path_to_error` failure into a JSON:API error response.
///
/// True syntax/EOF failures stay at `400 Bad Request` with a single
/// `invalid_json` error — there's no usable field path to point at. Structural
/// data errors (missing field, wrong type, duplicate field) become `422
/// Unprocessable Entity` with `source.pointer` set to the offending JSON
/// pointer, so clients can show per-field validation errors the same way they
/// already do for handler-level validation.
fn deserialize_error_response(err: &serde_path_to_error::Error<serde_json::Error>) -> Response {
    let path = err.path().to_string();
    let inner = err.inner();
    let category = inner.classify();
    let raw_message = inner.to_string();
    let message = strip_position(&raw_message);

    match category {
        Category::Syntax | Category::Eof | Category::Io => ErrorDocument::single(
            StatusCode::BAD_REQUEST,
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

/// Strip the trailing ` at line N column M` that `serde_json::Error::Display`
/// appends — useful for end-user-facing detail strings, since column numbers
/// from a JSON byte offset rarely line up with what the client typed.
fn strip_position(message: &str) -> &str {
    message
        .split_once(" at line ")
        .map_or(message, |(before, _)| before)
}

/// Pull the missing field name out of a serde "missing field" error message so
/// the JSON pointer can include it as a final segment.
fn parse_missing_field(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("missing field `")?;
    rest.split('`').next()
}

/// Map a `Category::Data` error to `(code, pointer, detail)`.
fn classify_data_error(path: &str, message: &str) -> (&'static str, String, String) {
    let base_pointer = path_to_pointer(path);
    if let Some(field) = parse_missing_field(message) {
        let pointer = if base_pointer.is_empty() {
            format!("/{}", escape_pointer_segment(field))
        } else {
            format!("{base_pointer}/{}", escape_pointer_segment(field))
        };
        return (
            "missing_field",
            pointer,
            format!("missing required field `{field}`"),
        );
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

fn content_type_is_json(headers: &http::HeaderMap) -> bool {
    let Some(ct) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let Ok(s) = ct.to_str() else { return false };
    let mime = s.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/json")
        || mime.eq_ignore_ascii_case("application/vnd.api+json")
}
