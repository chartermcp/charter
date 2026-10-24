//! Wraps [`axum::extract::Query`] so a malformed query string renders the
//! same JSON:API `ErrorDocument` every other error path in these handlers
//! produces, instead of axum's plain-text `QueryRejection` body.

use crate::http::JsonApiRespond;
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequestParts, Query as AxumQuery};
use axum::http::request::Parts;
use axum::response::Response;
use kernel::validation::{ErrorDocument, ErrorSource, JsonApiError};
use serde::de::DeserializeOwned;

/// Drop-in replacement for `axum::extract::Query<T>`; same `Query(value)`
/// destructuring, but a failed parse rejects with an `ErrorDocument` instead
/// of plain text.
#[derive(Debug)]
pub(crate) struct Query<T>(pub T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Response;

    // `FromRequestParts` declares this method async; parsing a URI query
    // needs nothing awaited.
    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        AxumQuery::<T>::try_from_uri(&parts.uri)
            .map(|AxumQuery(value)| Self(value))
            .map_err(|rejection| query_rejection_response(&rejection))
    }
}

fn query_rejection_response(rejection: &QueryRejection) -> Response {
    let status = rejection.status();
    let detail = rejection.body_text();
    let parameter = parameter_name(&detail).map(str::to_owned);
    ErrorDocument {
        errors: vec![JsonApiError {
            status: status.as_u16().to_string(),
            code: "invalid_query_parameter",
            title: "Bad Request",
            detail,
            source: Some(ErrorSource {
                pointer: None,
                parameter,
            }),
        }],
    }
    .into_response_with(status)
}

/// Pull the offending field name out of axum's rejection message
/// (`"Failed to deserialize query string: <field>: <cause>"`, per
/// `serde_path_to_error`), when the failure could be attributed to one field.
fn parameter_name(detail: &str) -> Option<&str> {
    let rest = detail.strip_prefix("Failed to deserialize query string: ")?;
    let (candidate, cause) = rest.split_once(": ")?;
    (!candidate.is_empty() && !cause.is_empty()).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use axum::extract::FromRequestParts;
    use axum::http::request::Parts;
    use axum::http::{Request, StatusCode};
    use serde::Deserialize;
    use serde_json::Value;
    use uuid::Uuid;

    use super::Query;

    #[derive(Debug, Deserialize)]
    struct Params {
        resource_id: Option<Uuid>,
    }

    fn parts(uri: &str) -> Parts {
        Request::builder().uri(uri).body(()).unwrap().into_parts().0
    }

    async fn body_json(resp: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn valid_uuid_passes_through_unchanged() {
        let mut parts = parts("http://x/?resource_id=8c3e2f1a-0000-0000-0000-000000000000");
        let Query(value) = Query::<Params>::from_request_parts(&mut parts, &())
            .await
            .expect("well-formed UUID must parse");
        assert_eq!(
            value.resource_id,
            Some(Uuid::parse_str("8c3e2f1a-0000-0000-0000-000000000000").unwrap())
        );
    }

    #[tokio::test]
    async fn missing_optional_param_passes_through_unchanged() {
        let mut parts = parts("http://x/");
        let Query(value) = Query::<Params>::from_request_parts(&mut parts, &())
            .await
            .expect("no params must parse");
        assert_eq!(value.resource_id, None);
    }

    #[tokio::test]
    async fn malformed_uuid_is_a_json_api_bad_request() {
        let mut parts = parts("http://x/?resource_id=not-a-uuid");
        let err = Query::<Params>::from_request_parts(&mut parts, &())
            .await
            .expect_err("malformed UUID must be rejected");
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);

        let body = body_json(err).await;
        assert_eq!(body["errors"][0]["status"], "400");
        assert_eq!(body["errors"][0]["code"], "invalid_query_parameter");
        assert_eq!(body["errors"][0]["source"]["parameter"], "resource_id");
        let detail = body["errors"][0]["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains("resource_id"),
            "detail should mention the offending field: {detail}"
        );
    }

    #[tokio::test]
    async fn error_body_is_jsonapi_content_type() {
        let mut parts = parts("http://x/?resource_id=not-a-uuid");
        let err = Query::<Params>::from_request_parts(&mut parts, &())
            .await
            .expect_err("malformed UUID must be rejected");
        assert_eq!(
            err.headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some(kernel::validation::JSONAPI_CONTENT_TYPE)
        );
    }
}
