//! Backend-agnostic error type for the [`crate::Database`] port. Mirrors the
//! structured constraint-violation variants the Postgres `kernel` classifies,
//! minus anything sqlx-specific — the raw-driver case becomes [`DatabaseError::Backend`].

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
    /// Any raw driver failure with no structured classification.
    #[error("{0}")]
    Backend(#[source] sqlx::Error),
    /// An internal invariant was violated (e.g. an `INSERT ... RETURNING`
    /// produced no row). Not a driver error, so there's no `sqlx::Error` to
    /// attach as a source.
    #[error("{0}")]
    Internal(String),
}

pub type DatabaseResult<T> = Result<T, DatabaseError>;

/// Classify a raw `sqlx::Error` into a structured constraint-violation variant
/// when possible, otherwise carry it as [`DatabaseError::Backend`].
/// Lives here (not the `Database` impl modules) because the orphan rule
/// requires `DatabaseError` to own the conversion.
impl From<sqlx::Error> for DatabaseError {
    fn from(err: sqlx::Error) -> Self {
        use sqlx::error::ErrorKind;
        use sqlx::postgres::PgDatabaseError;

        let Some(db_err) = err.as_database_error() else {
            return Self::Backend(err);
        };
        let pg = db_err.try_downcast_ref::<PgDatabaseError>();
        let constraint = pg.and_then(|p| p.constraint()).map(str::to_owned);
        let detail = pg.and_then(|p| p.detail()).map(str::to_owned);
        let column = pg.and_then(|p| p.column()).map(str::to_owned);
        let kind = db_err.kind();

        match kind {
            ErrorKind::UniqueViolation => Self::UniqueViolation { constraint, detail },
            ErrorKind::ForeignKeyViolation => Self::ForeignKeyViolation { constraint, detail },
            ErrorKind::NotNullViolation => Self::NotNullViolation { column },
            ErrorKind::CheckViolation => Self::CheckViolation { constraint },
            ErrorKind::ExclusionViolation | ErrorKind::Other | _ => Self::Backend(err),
        }
    }
}

/// Lift a port error into the Postgres `kernel::Error`, so typed repositories
/// (which return `kernel::Result`) can `?` on `Database` calls. Structured
/// violations map 1:1, letting callers classify them (e.g. unique violation →
/// HTTP 409); [`DatabaseError::Backend`] carries its `sqlx::Error` straight
/// through, and [`DatabaseError::Internal`] has no driver-error analogue so it
/// keeps its own catch-all variant rather than being misfiled as `Protocol`.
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
            DatabaseError::Backend(err) => Self::Sqlx(err),
            DatabaseError::Internal(msg) => Self::Internal(msg),
        }
    }
}

/// The reverse of the `From<DatabaseError>` conversion above, so code that
/// calls a `kernel::Result`-returning typed repository from a
/// `DatabaseResult`-returning context (e.g. `Postgres::connect`) can `?`
/// directly instead of hand-stringifying the error.
impl From<kernel::Error> for DatabaseError {
    fn from(err: kernel::Error) -> Self {
        match err {
            kernel::Error::InvalidJsonKey(key) => Self::InvalidJsonKey(key),
            kernel::Error::UniqueViolation { constraint, detail } => {
                Self::UniqueViolation { constraint, detail }
            }
            kernel::Error::ForeignKeyViolation { constraint, detail } => {
                Self::ForeignKeyViolation { constraint, detail }
            }
            kernel::Error::NotNullViolation { column } => Self::NotNullViolation { column },
            kernel::Error::CheckViolation { constraint } => Self::CheckViolation { constraint },
            kernel::Error::Sqlx(err) => Self::Backend(err),
            kernel::Error::Internal(msg) => Self::Internal(msg),
        }
    }
}
