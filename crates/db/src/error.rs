//! Backend-agnostic error type for the [`crate::Database`] port.
//!
//! Mirrors the structured constraint-violation variants that the Postgres
//! `kernel` classifies, minus anything sqlx-specific: the raw-driver case becomes
//! [`DatabaseError::Backend`]. `From<sqlx::Error>` applies the same classification
//! the kernel uses.

#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("invalid jsonb key or path: {0}")]
    InvalidJsonKey(String),
    #[error("unique violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    UniqueViolation {
        constraint: Option<String>,
        detail: Option<String>,
    },
    #[error("foreign key violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    ForeignKeyViolation {
        constraint: Option<String>,
        detail: Option<String>,
    },
    #[error("not-null violation{}", .column.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    NotNullViolation { column: Option<String> },
    #[error("check violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    CheckViolation { constraint: Option<String> },
    /// Any backend failure with no structured classification (in place of
    /// wrapping a raw driver error).
    #[error("{0}")]
    Backend(String),
}

pub type DatabaseResult<T> = Result<T, DatabaseError>;

/// Classify a raw `sqlx::Error` into a structured constraint-violation variant
/// when possible, otherwise carry its message as [`DatabaseError::Backend`].
/// This is the same logic the Postgres kernel applies; it lives here because
/// `DatabaseError` owns the conversion and the orphan rule forbids it in the
/// `Database` impl modules.
impl From<sqlx::Error> for DatabaseError {
    fn from(err: sqlx::Error) -> Self {
        use sqlx::error::ErrorKind;
        use sqlx::postgres::PgDatabaseError;

        let Some(db_err) = err.as_database_error() else {
            return Self::Backend(err.to_string());
        };
        let pg = db_err.try_downcast_ref::<PgDatabaseError>();
        let constraint = pg.and_then(|p| p.constraint()).map(str::to_owned);
        let detail = pg.and_then(|p| p.detail()).map(str::to_owned);
        let column = pg.and_then(|p| p.column()).map(str::to_owned);

        match db_err.kind() {
            ErrorKind::UniqueViolation => Self::UniqueViolation { constraint, detail },
            ErrorKind::ForeignKeyViolation => Self::ForeignKeyViolation { constraint, detail },
            ErrorKind::NotNullViolation => Self::NotNullViolation { column },
            ErrorKind::CheckViolation => Self::CheckViolation { constraint },
            ErrorKind::ExclusionViolation | ErrorKind::Other | _ => Self::Backend(err.to_string()),
        }
    }
}

/// Lift a port error into the Postgres `kernel::Error`, so the typed
/// repositories (which return `kernel::Result`) can `?` on `Database` calls.
///
/// Structured constraint violations map 1:1 — that's what lets callers keep
/// classifying them (e.g. a unique violation → HTTP 409). The unstructured
/// [`DatabaseError::Backend`] case has no `kernel::Error` analogue, so it rides
/// in as `Sqlx(Protocol)` (the same catch-all bucket a raw driver error lands in).
impl From<DatabaseError> for kernel::Error {
    fn from(err: DatabaseError) -> Self {
        match err {
            DatabaseError::InvalidJsonKey(key) => Self::InvalidJsonKey(key),
            DatabaseError::UniqueViolation { constraint, detail } => {
                Self::UniqueViolation { constraint, detail }
            }
            DatabaseError::ForeignKeyViolation { constraint, detail } => {
                Self::ForeignKeyViolation { constraint, detail }
            }
            DatabaseError::NotNullViolation { column } => Self::NotNullViolation { column },
            DatabaseError::CheckViolation { constraint } => Self::CheckViolation { constraint },
            DatabaseError::Backend(msg) => Self::Sqlx(sqlx::Error::Protocol(msg)),
        }
    }
}
