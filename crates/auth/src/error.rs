use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("missing or invalid body field: {0}")]
    BadRequest(&'static str),

    #[error("invalid credentials")]
    InvalidCredentials,

    #[error("email already registered")]
    EmailTaken,

    #[error("session not found or expired")]
    SessionExpired,

    #[error("not signed in")]
    Unauthenticated,

    #[error("forbidden")]
    Forbidden,

    #[error("password hashing failed")]
    Password,

    #[error(transparent)]
    Db(#[from] db::Error),
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "BAD_REQUEST"),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, "INVALID_CREDENTIALS"),
            Self::EmailTaken => (StatusCode::CONFLICT, "EMAIL_TAKEN"),
            Self::SessionExpired => (StatusCode::UNAUTHORIZED, "SESSION_EXPIRED"),
            Self::Unauthenticated => (StatusCode::UNAUTHORIZED, "UNAUTHENTICATED"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            Self::Password => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
            Self::Db(db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("idx_user_email") =>
            {
                (StatusCode::CONFLICT, "EMAIL_TAKEN")
            }
            Self::Db(_) => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
        };

        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = ?self, "auth handler error");
        }

        let body = Json(json!({
            "message": self.to_string(),
            "code": code,
        }));
        (status, body).into_response()
    }
}

pub type AuthResult<T> = Result<T, AuthError>;
