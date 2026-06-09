use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use validation::{
    ErrorDocument, ErrorSource, JSONAPI_CONTENT_TYPE, JsonApiError, ValidationErrors,
};

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("missing or invalid body field: {0}")]
    BadRequest(&'static str),

    /// One or more business-rule violations (e.g. password policy) that should
    /// be reported together. Rendered as a `422` with the shared multi-error
    /// JSON:API envelope.
    #[error(transparent)]
    Validation(#[from] ValidationErrors),

    /// JSON deserialization or content-type rejection. Carries the rejection
    /// message verbatim so clients see exactly which field was missing or
    /// malformed.
    #[error("{0}")]
    InvalidJson(String),

    #[error("invalid credentials")]
    InvalidCredentials,

    #[error("session not found or expired")]
    SessionExpired,

    #[error("not signed in")]
    Unauthenticated,

    #[error("forbidden")]
    Forbidden,

    #[error("password hashing failed")]
    Password,

    /// Brute-force protection tripped: too many failed attempts. The `Retry-After`
    /// header on the response carries `retry_after_secs`.
    #[error("too many failed attempts; retry in {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },

    #[error(transparent)]
    Db(#[from] db::Error),
}

/// Static descriptor for a variant's HTTP status + JSON:API `title` + `code`.
struct Mapped {
    status: StatusCode,
    title: &'static str,
    code: &'static str,
}

impl AuthError {
    fn mapped(&self) -> Mapped {
        match self {
            Self::BadRequest(_) => Mapped {
                status: StatusCode::BAD_REQUEST,
                title: "Bad Request",
                code: "BAD_REQUEST",
            },
            // Rendered directly via `ValidationErrors::into_response` (see
            // `into_response` below); this arm only keeps the match exhaustive.
            Self::Validation(_) => Mapped {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                title: "Validation Error",
                code: "VALIDATION_ERROR",
            },
            Self::InvalidJson(_) => Mapped {
                status: StatusCode::BAD_REQUEST,
                title: "Invalid JSON Body",
                code: "INVALID_JSON",
            },
            Self::InvalidCredentials => Mapped {
                status: StatusCode::UNAUTHORIZED,
                title: "Invalid Credentials",
                code: "INVALID_CREDENTIALS",
            },
            Self::SessionExpired => Mapped {
                status: StatusCode::UNAUTHORIZED,
                title: "Session Expired",
                code: "SESSION_EXPIRED",
            },
            Self::Unauthenticated => Mapped {
                status: StatusCode::UNAUTHORIZED,
                title: "Unauthenticated",
                code: "UNAUTHENTICATED",
            },
            Self::Forbidden => Mapped {
                status: StatusCode::FORBIDDEN,
                title: "Forbidden",
                code: "FORBIDDEN",
            },
            Self::RateLimited { .. } => Mapped {
                status: StatusCode::TOO_MANY_REQUESTS,
                title: "Too Many Requests",
                code: "RATE_LIMITED",
            },
            // Don't leak duplicate-email status: a race past the pre-check
            // collapses into the same generic 400 the handler uses for any
            // rejected email input, so callers can't enumerate accounts.
            Self::Db(db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("idx_user_email") =>
            {
                Mapped {
                    status: StatusCode::BAD_REQUEST,
                    title: "Bad Request",
                    code: "BAD_REQUEST",
                }
            }
            Self::Password | Self::Db(_) => Mapped {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                title: "Internal Server Error",
                code: "INTERNAL_ERROR",
            },
        }
    }

    /// Public-facing `detail` string. Defaults to `Display`, but variants that
    /// would leak internals (e.g. a DB constraint name) override it here.
    fn detail(&self) -> String {
        match self {
            Self::Db(db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("idx_user_email") =>
            {
                // Match the BadRequest("email") wording exactly so duplicate
                // and invalid-format emails produce byte-identical responses.
                "missing or invalid body field: email".to_owned()
            }
            Self::BadRequest(_)
            | Self::Validation(_)
            | Self::InvalidJson(_)
            | Self::InvalidCredentials
            | Self::SessionExpired
            | Self::Unauthenticated
            | Self::Forbidden
            | Self::Password
            | Self::RateLimited { .. }
            | Self::Db(_) => self.to_string(),
        }
    }

    /// Optional `source.pointer` — points the client at the part of their
    /// request that's broken (only `InvalidJson` currently surfaces this).
    fn jsonapi_source(&self) -> Option<ErrorSource> {
        match self {
            Self::InvalidJson(_) => Some(ErrorSource {
                pointer: Some("/data".to_owned()),
                parameter: None,
            }),
            Self::BadRequest(_)
            | Self::Validation(_)
            | Self::InvalidCredentials
            | Self::SessionExpired
            | Self::Unauthenticated
            | Self::Forbidden
            | Self::Password
            | Self::RateLimited { .. }
            | Self::Db(_) => None,
        }
    }
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        // Multi-error rule failures (e.g. password policy) are emitted by the
        // shared validation envelope so every failed rule is reported at once,
        // each with its own `source.pointer`.
        if let Self::Validation(errors) = self {
            return errors.into_response();
        }

        let m = self.mapped();
        let source = self.jsonapi_source();

        if m.status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = ?self, "auth handler error");
        }

        let retry_after = if let Self::RateLimited { retry_after_secs } = &self {
            Some(*retry_after_secs)
        } else {
            None
        };

        let doc = ErrorDocument {
            errors: vec![JsonApiError {
                status: m.status.as_u16().to_string(),
                code: m.code,
                title: m.title,
                detail: self.detail(),
                source,
            }],
        };

        let mut response = doc.into_response_with(m.status);
        // Ensure content-type stays JSON:API (the helper already sets it, but
        // being explicit costs nothing).
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(JSONAPI_CONTENT_TYPE),
        );
        if let Some(secs) = retry_after
            && let Ok(value) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

pub type AuthResult<T> = Result<T, AuthError>;
