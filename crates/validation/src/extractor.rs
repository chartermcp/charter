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
///
/// Steps 1–3 are the parse pipeline shared with [`Parsed<T>`]; step 4 is what
/// distinguishes the two. Reach for `Parsed<T>` instead when `T`'s business
/// rules can't be checked synchronously (see its docs for why that comes up).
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
        let value: T = parse_json_body(req, state).await?;
        value.validate().map_err(ValidationErrors::into_response)?;
        Ok(Self(value))
    }
}

/// Axum extractor for a JSON body that is parsed but never validated.
///
/// This is the parse-only counterpart to [`Valid<T>`]: it runs the identical
/// 400/415/422 pipeline documented on `Valid<T>` — content-type check,
/// empty-body check, then `serde_path_to_error`-mapped deserialization — but
/// it never calls `T::validate()`. There is no `Validate` bound on `T` at
/// all, so this extractor works for plain DTOs that don't (or can't)
/// implement it.
///
/// It exists for the `registry` crate's request DTOs (resources, fields,
/// permissions), whose business-rule validation moved out of the extractor
/// and into the `registry` service layer. Update validation there needs to
/// read the existing row from the database to resolve a field's effective
/// post-patch type (e.g. "is this rename still consistent with the column's
/// declared type once the patch is applied?"), and a synchronous
/// `FromRequest` extractor has no way to await a DB query as part of
/// deserializing the body. So `Parsed<T>` hands the handler a clean, typed,
/// well-formed value, and the handler (or the `registry` service it calls)
/// performs validation asynchronously against live state.
///
/// Use `Valid<T>` instead whenever `T::validate()` can run synchronously
/// against the request body alone — that remains the default for the rest
/// of the API.
pub struct Parsed<T>(pub T);

impl<S, T> FromRequest<S> for Parsed<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(
        req: Request<axum::body::Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(parse_json_body(req, state).await?))
    }
}

/// Shared parse pipeline for [`Valid<T>`] and [`Parsed<T>`].
///
/// Verifies `Content-Type` is JSON, reads the body, rejects an empty body
/// with `400 invalid_json`, then deserializes via `serde_path_to_error` and
/// maps any failure through [`deserialize_error_response`]. Contains no
/// validation logic — callers decide whether to run `T::validate()`
/// afterwards.
async fn parse_json_body<S, T>(req: Request<axum::body::Body>, state: &S) -> Result<T, Response>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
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
    serde_path_to_error::deserialize(de).map_err(|err| deserialize_error_response(&err))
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

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use serde::Deserialize;
    use serde_json::Value;

    use super::*;
    use crate::FieldError;

    /// Test-only DTO whose `validate()` always fails, regardless of content.
    /// Used to prove `Parsed<T>` never calls it while `Valid<T>` does.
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

    async fn body_json(body: Body) -> Value {
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Unwrap the rejection out of a `FromRequest` result. Neither `Valid<T>`
    /// nor `Parsed<T>` derives `Debug`, so `Result::unwrap_err` isn't
    /// available directly.
    fn expect_rejection<T>(result: Result<T, Response>) -> Response {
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
        // Sanity check: the identical body that sails through `Parsed<Thing>`
        // above is rejected by `Valid<Thing>`, since `Thing::validate()`
        // always errors. This is what proves `Parsed<T>` is skipping step 4.
        let req = request(Some("application/json"), r#"{"name":"ok"}"#);
        let err = expect_rejection(Valid::<Thing>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "always_fails");
    }

    #[tokio::test]
    async fn parsed_rejects_wrong_content_type() {
        let req = request(Some("text/plain"), r#"{"name":"ok"}"#);
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn parsed_rejects_empty_body() {
        let req = request(Some("application/json"), "");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "invalid_json");
    }

    #[tokio::test]
    async fn parsed_rejects_malformed_json() {
        let req = request(Some("application/json"), "{not json");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "invalid_json");
    }

    #[tokio::test]
    async fn parsed_rejects_missing_required_field() {
        let req = request(Some("application/json"), "{}");
        let err = expect_rejection(Parsed::<Thing>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "missing_field");
        assert_eq!(body["errors"][0]["source"]["pointer"], "/name");
    }
}
