//! Backend-agnostic error type for the storage port.
//!
//! Mirrors the structured constraint-violation variants that the Postgres
//! kernel classifies, minus anything sqlx-specific: the raw-driver case becomes
//! [`Error::Backend`] so this type compiles for `wasm32`. The `sqlx`-feature
//! build adds `From<sqlx::Error>` (with the same classification the kernel uses)
//! so the Postgres `db` crate can keep using `?` directly.

#[derive(Debug, thiserror::Error)]
pub enum Error {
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
    /// Any backend failure with no structured classification (the wasm-safe
    /// replacement for wrapping a raw `sqlx::Error`).
    #[error("{0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Classify a raw `sqlx::Error` into a structured constraint-violation variant
/// when possible, otherwise carry its message as [`Error::Backend`]. This is the
/// same logic the Postgres kernel applies; it lives here (behind the `sqlx`
/// feature) because `Error` owns the conversion and the orphan rule forbids it
/// living in `db`.
#[cfg(feature = "sqlx")]
impl From<sqlx::Error> for Error {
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
