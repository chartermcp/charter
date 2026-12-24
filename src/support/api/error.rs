//! JSON:API style error documents for the REST API.

use laravel::prelude::*;
use serde_json::{Map, Value, json};

/// One entry of the `errors` array.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub detail: String,
    pointer: Option<String>,
    parameter: Option<String>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code,
            detail: detail.into(),
            pointer: None,
            parameter: None,
        }
    }

    pub fn unauthenticated(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthenticated", detail)
    }

    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", detail)
    }

    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", detail)
    }

    pub fn invalid_json(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_json", detail)
    }

    pub fn unsupported_media_type(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type", detail)
    }

    pub fn type_mismatch(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "type_mismatch", detail)
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", detail)
    }

    pub fn invalid_query_param(parameter: &str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_query_param", detail).parameter(parameter)
    }

    pub fn field_not_sortable(parameter: &str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "field_not_sortable", detail).parameter(parameter)
    }

    pub fn field_not_searchable(parameter: &str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "field_not_searchable", detail).parameter(parameter)
    }

    /// A field-level validation failure such as `required` or `min_length`.
    pub fn validation(code: &'static str, field: &str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, code, detail).pointer(format!("/data/attributes/{field}"))
    }

    #[must_use]
    pub fn pointer(mut self, pointer: impl Into<String>) -> Self {
        self.pointer = Some(pointer.into());
        self
    }

    #[must_use]
    pub fn parameter(mut self, parameter: impl Into<String>) -> Self {
        self.parameter = Some(parameter.into());
        self
    }

    fn title(&self) -> &'static str {
        match self.status {
            StatusCode::BAD_REQUEST => "Bad Request",
            StatusCode::UNAUTHORIZED => "Unauthorized",
            StatusCode::FORBIDDEN => "Forbidden",
            StatusCode::NOT_FOUND => "Not Found",
            StatusCode::CONFLICT => "Conflict",
            StatusCode::UNPROCESSABLE_ENTITY => "Unprocessable Entity",
            StatusCode::UNSUPPORTED_MEDIA_TYPE => "Unsupported Media Type",
            _ => "Error",
        }
    }

    fn to_json(&self) -> Value {
        let mut error = Map::new();
        error.insert("status".into(), json!(self.status.as_u16().to_string()));
        error.insert("code".into(), json!(self.code));
        error.insert("title".into(), json!(self.title()));
        error.insert("detail".into(), json!(self.detail));

        let source = match (&self.pointer, &self.parameter) {
            (Some(pointer), _) => Some(json!({ "pointer": pointer })),
            (None, Some(parameter)) => Some(json!({ "parameter": parameter })),
            (None, None) => None,
        };

        if let Some(source) = source {
            error.insert("source".into(), source);
        }

        Value::Object(error)
    }
}

/// Everything wrong with one request. The document status is the first error's.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiErrors(Vec<ApiError>);

impl ApiErrors {
    /// `Ok(())` when nothing was collected.
    pub fn check(errors: Vec<ApiError>) -> Result<(), Self> {
        if errors.is_empty() { Ok(()) } else { Err(Self(errors)) }
    }

    pub fn errors(&self) -> &[ApiError] {
        &self.0
    }
}

impl From<ApiError> for ApiErrors {
    fn from(error: ApiError) -> Self {
        Self(vec![error])
    }
}

impl From<Vec<ApiError>> for ApiErrors {
    fn from(errors: Vec<ApiError>) -> Self {
        Self(errors)
    }
}

impl IntoResponse for ApiErrors {
    fn into_response(self) -> Response {
        let status = self
            .0
            .first()
            .map_or(StatusCode::INTERNAL_SERVER_ERROR, |error| error.status);
        let errors = self.0.iter().map(ApiError::to_json).collect::<Vec<_>>();

        (status, Json(json!({ "errors": errors })))
            .into_response()
            .with_header("content-type", "application/vnd.api+json")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        ApiErrors::from(self).into_response()
    }
}
