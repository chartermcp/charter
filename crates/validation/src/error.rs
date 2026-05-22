use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// One failed check tied to a specific field.
#[derive(Debug, Clone, Serialize)]
pub struct FieldError {
    pub field: String,
    pub code: &'static str,
    pub message: String,
}

/// Aggregated validation result returned when the body parsed cleanly but
/// failed one or more rules.
#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("validation failed: {} error(s)", errors.len())]
pub struct ValidationErrors {
    pub errors: Vec<FieldError>,
}

/// Wire shape for every error response from the validation layer.
///
/// The contract clients can rely on:
///   - `error` is a stable machine-readable code (`validation_failed`,
///     `invalid_json`, `missing_content_type`, `payload_too_large`).
///   - `message` is a human-readable summary safe to surface in UIs.
///   - `errors` is populated only for `validation_failed`; each entry has its
///     own `field` / `code` / `message`.
#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub error: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<FieldError>>,
}

impl ErrorBody {
    pub fn into_response_with(self, status: StatusCode) -> Response {
        (status, Json(self)).into_response()
    }
}

impl IntoResponse for ValidationErrors {
    fn into_response(self) -> Response {
        ErrorBody {
            error: "validation_failed",
            message: "Request body failed validation".to_string(),
            errors: Some(self.errors),
        }
        .into_response_with(StatusCode::UNPROCESSABLE_ENTITY)
    }
}
