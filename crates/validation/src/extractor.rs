use axum::body::Bytes;
use axum::extract::FromRequest;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;

use crate::error::ErrorDocument;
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
        let value: T = serde_path_to_error::deserialize(de).map_err(|err| {
            let path = err.path().to_string();
            let inner = err.into_inner();
            let detail = if path.is_empty() || path == "." {
                format!("Request body is not valid JSON: {inner}")
            } else {
                format!("Request body is not valid JSON at `{path}`: {inner}")
            };
            ErrorDocument::single(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "Invalid JSON",
                detail,
            )
            .into_response_with(StatusCode::BAD_REQUEST)
        })?;

        value.validate().map_err(ValidationErrors::into_response)?;
        Ok(Self(value))
    }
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
