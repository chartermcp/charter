#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]
//! Shared persistence kernel for the database-backed crates.
//!
//! Holds the Postgres [`Pool`] alias, the structured [`Error`] type (with its
//! constraint-violation classification), and [`connect`]. It depends on nothing
//! else in the workspace, so bounded contexts such as `fields` can own their
//! repositories without cycling back through the larger `db` crate.
//!
//! The kernel reads no environment variables: connection settings arrive as a
//! [`ConnectOptions`] value. Resolving those settings — from flags, a config
//! file, or the environment — is the composition root's job.

use sqlx::PgPool;
use sqlx::error::ErrorKind;
use sqlx::postgres::{PgDatabaseError, PgPoolOptions};

pub use sqlx::PgPool as Pool;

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
    #[error(transparent)]
    Sqlx(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        classify_error(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Classify a raw `sqlx::Error` into one of the structured constraint-violation
/// variants when possible, otherwise wrap it as `Sqlx`. This is the only place
/// the crate inspects `PgDatabaseError` directly.
fn classify_error(err: sqlx::Error) -> Error {
    let Some(db_err) = err.as_database_error() else {
        return Error::Sqlx(err);
    };
    let pg = db_err.try_downcast_ref::<PgDatabaseError>();
    let constraint = pg.and_then(|p| p.constraint()).map(str::to_owned);
    let detail = pg.and_then(|p| p.detail()).map(str::to_owned);
    let column = pg.and_then(|p| p.column()).map(str::to_owned);

    match db_err.kind() {
        ErrorKind::UniqueViolation => Error::UniqueViolation { constraint, detail },
        ErrorKind::ForeignKeyViolation => Error::ForeignKeyViolation { constraint, detail },
        ErrorKind::NotNullViolation => Error::NotNullViolation { column },
        ErrorKind::CheckViolation => Error::CheckViolation { constraint },
        ErrorKind::ExclusionViolation | ErrorKind::Other | _ => Error::Sqlx(err),
    }
}

/// Canonical column shape (name, `information_schema.columns.data_type`).
pub const STANDARD_COLUMNS: &[(&str, &str)] = &[
    ("id", "uuid"),
    ("created_at", "timestamp with time zone"),
    ("updated_at", "timestamp with time zone"),
    ("deleted_at", "timestamp with time zone"),
    ("data", "jsonb"),
];

/// Pool size used when [`ConnectOptions`] doesn't override it.
pub const DEFAULT_MAX_CONNECTIONS: u32 = 10;

/// Everything [`connect`] needs to open a pool.
///
/// The kernel never sources these itself. The composition root resolves them —
/// `charter serve` takes `--db` / `--max-connections` (with clap's `env`
/// fallbacks), tests pass a container URL — and hands the result down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOptions {
    /// libpq-style connection URL.
    pub url: String,
    /// Maximum pooled connections.
    pub max_connections: u32,
}

impl ConnectOptions {
    /// Options for `url` with [`DEFAULT_MAX_CONNECTIONS`].
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }

    /// Override the pool size.
    #[must_use]
    pub const fn with_max_connections(mut self, max_connections: u32) -> Self {
        self.max_connections = max_connections;
        self
    }
}

impl From<&str> for ConnectOptions {
    fn from(url: &str) -> Self {
        Self::new(url)
    }
}

impl From<String> for ConnectOptions {
    fn from(url: String) -> Self {
        Self::new(url)
    }
}

/// Open a pool from explicit [`ConnectOptions`].
///
/// The returned pool is cheap to clone and is shared by `Manager` and `Client`.
pub async fn connect(options: &ConnectOptions) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(options.max_connections)
        .connect(&options.url)
        .await
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "postgres://localhost/charter";

    #[test]
    fn new_applies_the_default_pool_size() {
        let opts = ConnectOptions::new(URL);
        assert_eq!(opts.url, URL);
        assert_eq!(opts.max_connections, DEFAULT_MAX_CONNECTIONS);
    }

    #[test]
    fn with_max_connections_overrides_the_default() {
        let opts = ConnectOptions::new(URL).with_max_connections(32);
        assert_eq!(opts.max_connections, 32);
        assert_eq!(opts.url, URL);
    }

    #[test]
    fn converts_from_borrowed_and_owned_urls() {
        assert_eq!(ConnectOptions::from(URL), ConnectOptions::new(URL));
        assert_eq!(
            ConnectOptions::from(URL.to_owned()),
            ConnectOptions::new(URL)
        );
    }
}
