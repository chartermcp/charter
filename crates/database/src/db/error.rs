//! Backend-agnostic error type for the [`crate::db::Database`] port. Mirrors the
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
    /// DDL was requested on a table in Charter's reserved `metadata_`
    /// namespace. See [`crate::Error::ReservedTableName`].
    #[error("`{0}` is in Charter's reserved `metadata_` table namespace")]
    ReservedTableName(String),
    /// An internal invariant was violated (e.g. an `INSERT ... RETURNING`
    /// produced no row). Not a driver error, so there's no `sqlx::Error` to
    /// attach as a source.
    #[error("{0}")]
    Internal(String),
}

impl DatabaseError {
    /// True when no connection could be opened within
    /// [`ConnectOptions::connect_timeout`](crate::ConnectOptions).
    #[must_use]
    pub const fn is_connect_timeout(&self) -> bool {
        matches!(self, Self::Backend(sqlx::Error::PoolTimedOut))
    }

    /// True when Postgres reports the relation is gone (`42P01`).
    ///
    /// Happens when a running server still routes to a resource whose table
    /// was dropped (for example by `charter import config --apply --prune`)
    /// while the in-process resource cache has not yet expired.
    #[must_use]
    pub fn is_undefined_table(&self) -> bool {
        let Self::Backend(err) = self else {
            return false;
        };
        err.as_database_error()
            .is_some_and(|db| db.code().as_deref() == Some("42P01"))
    }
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

/// Lift a port error into the Postgres `crate::Error`, so typed repositories
/// (which return `crate::Result`) can `?` on `Database` calls. Structured
/// violations map 1:1, letting callers classify them (e.g. unique violation →
/// HTTP 409); [`DatabaseError::Backend`] carries its `sqlx::Error` straight
/// through, and [`DatabaseError::Internal`] has no driver-error analogue so it
/// keeps its own catch-all variant rather than being misfiled as `Protocol`.
impl From<DatabaseError> for crate::Error {
    fn from(err: DatabaseError) -> Self {
        match err {
            DatabaseError::InvalidJsonKey(key) => Self::InvalidJsonKey(key),
            DatabaseError::ReservedTableName(name) => Self::ReservedTableName(name),
            DatabaseError::UniqueViolation { constraint, detail } => Self::UniqueViolation { constraint, detail },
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
/// calls a `crate::Result`-returning typed repository from a
/// `DatabaseResult`-returning context (e.g. `Postgres::connect`) can `?`
/// directly instead of hand-stringifying the error.
impl From<crate::Error> for DatabaseError {
    fn from(err: crate::Error) -> Self {
        match err {
            crate::Error::InvalidJsonKey(key) => Self::InvalidJsonKey(key),
            crate::Error::ReservedTableName(name) => Self::ReservedTableName(name),
            crate::Error::UniqueViolation { constraint, detail } => Self::UniqueViolation { constraint, detail },
            crate::Error::ForeignKeyViolation { constraint, detail } => {
                Self::ForeignKeyViolation { constraint, detail }
            }
            crate::Error::NotNullViolation { column } => Self::NotNullViolation { column },
            crate::Error::CheckViolation { constraint } => Self::CheckViolation { constraint },
            crate::Error::Sqlx(err) => Self::Backend(err),
            crate::Error::Internal(msg) => Self::Internal(msg),
            crate::Error::UnsupportedScheme(scheme) => {
                Self::Internal(format!("unsupported DATABASE_URL scheme `{scheme}`"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::error::{DatabaseError as SqlxDatabaseError, ErrorKind};
    use std::fmt;

    #[test]
    fn only_a_pool_timeout_counts_as_a_connect_timeout() {
        assert!(DatabaseError::Backend(sqlx::Error::PoolTimedOut).is_connect_timeout());
        assert!(!DatabaseError::Backend(sqlx::Error::PoolClosed).is_connect_timeout());
        assert!(!DatabaseError::Internal("x".to_owned()).is_connect_timeout());
    }

    /// A `dyn sqlx::error::DatabaseError` stand-in so the `ErrorKind` match in
    /// `From<sqlx::Error>` can be driven directly, since the real
    /// `PgDatabaseError` can only be produced by an actual Postgres round trip.
    #[derive(Debug)]
    struct FakeDbError {
        kind: ErrorKind,
        code: Option<&'static str>,
        message: &'static str,
    }

    impl fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl std::error::Error for FakeDbError {}

    impl SqlxDatabaseError for FakeDbError {
        fn message(&self) -> &str {
            self.message
        }

        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            self.code.map(std::borrow::Cow::Borrowed)
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            // `ErrorKind` is `#[non_exhaustive]` and not `Copy`, so rebuild it
            // from the stored variant instead of moving out of `&self`.
            match self.kind {
                ErrorKind::UniqueViolation => ErrorKind::UniqueViolation,
                ErrorKind::ForeignKeyViolation => ErrorKind::ForeignKeyViolation,
                ErrorKind::NotNullViolation => ErrorKind::NotNullViolation,
                ErrorKind::CheckViolation => ErrorKind::CheckViolation,
                ErrorKind::ExclusionViolation => ErrorKind::ExclusionViolation,
                ErrorKind::Other | _ => ErrorKind::Other,
            }
        }
    }

    fn sqlx_error_with_kind(kind: ErrorKind) -> sqlx::Error {
        sqlx::Error::Database(Box::new(FakeDbError {
            kind,
            code: None,
            message: "fake db error",
        }))
    }

    fn sqlx_error_with_code(code: &'static str, message: &'static str) -> sqlx::Error {
        sqlx::Error::Database(Box::new(FakeDbError {
            kind: ErrorKind::Other,
            code: Some(code),
            message,
        }))
    }

    #[test]
    fn undefined_table_is_detected_from_postgres_sqlstate() {
        let err = DatabaseError::Backend(sqlx_error_with_code("42P01", "relation \"lists\" does not exist"));
        assert!(err.is_undefined_table());
    }

    #[test]
    fn other_backend_errors_are_not_undefined_table() {
        let err = DatabaseError::Backend(sqlx_error_with_code("XX000", "relation \"lists\" permission denied"));
        assert!(!err.is_undefined_table());
        assert!(!DatabaseError::Internal("x".to_owned()).is_undefined_table());
    }

    #[test]
    fn row_not_found_classifies_as_backend() {
        let err: DatabaseError = sqlx::Error::RowNotFound.into();
        assert!(matches!(err, DatabaseError::Backend(sqlx::Error::RowNotFound)));
    }

    #[test]
    fn unique_violation_kind_classifies_as_unique_violation_variant() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::UniqueViolation).into();
        assert!(matches!(err, DatabaseError::UniqueViolation { .. }));
    }

    #[test]
    fn foreign_key_violation_kind_classifies_as_foreign_key_violation_variant() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::ForeignKeyViolation).into();
        assert!(matches!(err, DatabaseError::ForeignKeyViolation { .. }));
    }

    #[test]
    fn not_null_violation_kind_classifies_as_not_null_violation_variant() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::NotNullViolation).into();
        assert!(matches!(err, DatabaseError::NotNullViolation { .. }));
    }

    #[test]
    fn check_violation_kind_classifies_as_check_violation_variant() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::CheckViolation).into();
        assert!(matches!(err, DatabaseError::CheckViolation { .. }));
    }

    #[test]
    fn exclusion_violation_kind_falls_back_to_backend() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::ExclusionViolation).into();
        assert!(matches!(err, DatabaseError::Backend(_)));
    }

    #[test]
    fn other_kind_falls_back_to_backend() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::Other).into();
        assert!(matches!(err, DatabaseError::Backend(_)));
    }

    #[test]
    fn non_postgres_database_error_carries_no_constraint_metadata() {
        let err: DatabaseError = sqlx_error_with_kind(ErrorKind::UniqueViolation).into();
        let DatabaseError::UniqueViolation { constraint, detail } = err else {
            panic!("expected UniqueViolation");
        };
        assert_eq!(constraint, None);
        assert_eq!(detail, None);
    }

    #[test]
    fn invalid_json_key_display_includes_key() {
        let err = DatabaseError::InvalidJsonKey("foo.bar".to_string());
        assert_eq!(err.to_string(), "invalid jsonb key or path: foo.bar");
    }

    #[test]
    fn unique_violation_display_includes_constraint_when_present() {
        let err = DatabaseError::UniqueViolation {
            constraint: Some("metadata_users_email_key".to_string()),
            detail: None,
        };
        assert_eq!(err.to_string(), "unique violation on `metadata_users_email_key`");
    }

    #[test]
    fn unique_violation_display_omits_constraint_when_absent() {
        let err = DatabaseError::UniqueViolation {
            constraint: None,
            detail: None,
        };
        assert_eq!(err.to_string(), "unique violation");
    }

    #[test]
    fn foreign_key_violation_display_includes_constraint_when_present() {
        let err = DatabaseError::ForeignKeyViolation {
            constraint: Some("fk_owner".to_string()),
            detail: None,
        };
        assert_eq!(err.to_string(), "foreign key violation on `fk_owner`");
    }

    #[test]
    fn not_null_violation_display_includes_column_when_present() {
        let err = DatabaseError::NotNullViolation {
            column: Some("name".to_string()),
        };
        assert_eq!(err.to_string(), "not-null violation on `name`");
    }

    #[test]
    fn check_violation_display_includes_constraint_when_present() {
        let err = DatabaseError::CheckViolation {
            constraint: Some("positive_amount".to_string()),
        };
        assert_eq!(err.to_string(), "check violation on `positive_amount`");
    }

    #[test]
    fn backend_display_delegates_to_source_error() {
        let err = DatabaseError::Backend(sqlx::Error::RowNotFound);
        assert_eq!(
            err.to_string(),
            "no rows returned by a query that expected to return at least one row"
        );
    }

    #[test]
    fn internal_display_is_the_message_verbatim() {
        let err = DatabaseError::Internal("invariant violated".to_string());
        assert_eq!(err.to_string(), "invariant violated");
    }

    #[test]
    fn structured_variants_round_trip_through_kernel_error() {
        let cases = [
            DatabaseError::InvalidJsonKey("k".to_string()),
            DatabaseError::UniqueViolation {
                constraint: Some("c".to_string()),
                detail: Some("d".to_string()),
            },
            DatabaseError::ForeignKeyViolation {
                constraint: Some("c".to_string()),
                detail: None,
            },
            DatabaseError::NotNullViolation {
                column: Some("col".to_string()),
            },
            DatabaseError::CheckViolation {
                constraint: Some("c".to_string()),
            },
            DatabaseError::Internal("boom".to_string()),
        ];

        for case in cases {
            let expected = case.to_string();
            let kernel_err: crate::Error = case.into();
            let round_tripped: DatabaseError = kernel_err.into();
            assert_eq!(round_tripped.to_string(), expected);
        }
    }

    #[test]
    fn backend_maps_to_kernel_sqlx_variant() {
        let err = DatabaseError::Backend(sqlx::Error::RowNotFound);
        let kernel_err: crate::Error = err.into();
        assert!(matches!(kernel_err, crate::Error::Sqlx(sqlx::Error::RowNotFound)));
    }

    #[test]
    fn kernel_sqlx_maps_to_backend() {
        let kernel_err = crate::Error::Sqlx(sqlx::Error::RowNotFound);
        let err: DatabaseError = kernel_err.into();
        assert!(matches!(err, DatabaseError::Backend(sqlx::Error::RowNotFound)));
    }
}
