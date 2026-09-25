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
//! Shared persistence kernel: [`Pool`] (Postgres or SQLite), the structured
//! [`Error`] type, and [`connect`]. Reads no environment variables itself —
//! callers resolve [`ConnectOptions`] and pass it in.

use std::path::Path;
use std::time::Duration;

use sqlx::error::ErrorKind;
use sqlx::postgres::{PgConnectOptions, PgDatabaseError, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{PgPool, SqlitePool};

/// Which SQL dialect a [`Pool`] / connection URL selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    Sqlite,
}

/// Open connection pool for either supported backend.
///
/// Selected at runtime from the `DATABASE_URL` scheme — see [`connect`].
#[derive(Debug, Clone)]
pub enum Pool {
    Postgres(PgPool),
    Sqlite(SqlitePool),
}

impl Pool {
    /// Dialect of this pool.
    #[must_use]
    pub const fn dialect(&self) -> Dialect {
        match self {
            Self::Postgres(_) => Dialect::Postgres,
            Self::Sqlite(_) => Dialect::Sqlite,
        }
    }

    /// Borrow the Postgres pool when this is one.
    #[must_use]
    pub const fn as_postgres(&self) -> Option<&PgPool> {
        match self {
            Self::Postgres(pool) => Some(pool),
            Self::Sqlite(_) => None,
        }
    }

    /// Borrow the SQLite pool when this is one.
    #[must_use]
    pub const fn as_sqlite(&self) -> Option<&SqlitePool> {
        match self {
            Self::Postgres(_) => None,
            Self::Sqlite(pool) => Some(pool),
        }
    }
}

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
    /// A caller asked for DDL on a table inside Charter's own
    /// [`RESERVED_TABLE_PREFIX`] namespace. Refused rather than run, since
    /// `CREATE TABLE IF NOT EXISTS` would silently no-op against the system
    /// table and hand the caller its rows.
    #[error("`{0}` is in Charter's reserved `metadata_` table namespace")]
    ReservedTableName(String),
    /// An internal invariant was violated, with no underlying driver error to
    /// attach as a source. The neutral catch-all for callers that have only a
    /// message, so they don't have to misfile it as a driver-level `Sqlx` variant.
    #[error("{0}")]
    Internal(String),
    /// `DATABASE_URL` used a scheme other than `postgres`/`postgresql`/`sqlite`.
    #[error("unsupported DATABASE_URL scheme `{0}` (expected postgres, postgresql, or sqlite)")]
    UnsupportedScheme(String),
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        classify_error(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Classify a raw `sqlx::Error` into a structured constraint-violation
/// variant when possible, otherwise wrap it as `Sqlx`.
fn classify_error(err: sqlx::Error) -> Error {
    let Some(db_err) = err.as_database_error() else {
        return Error::Sqlx(err);
    };
    // Prefer Postgres detail when present; SQLite still exposes kind().
    let pg = db_err.try_downcast_ref::<PgDatabaseError>();
    let constraint = pg
        .and_then(|p| p.constraint())
        .or_else(|| db_err.constraint())
        .map(str::to_owned);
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

/// Canonical column shape for Postgres (`information_schema.columns.data_type`).
pub const STANDARD_COLUMNS: &[(&str, &str)] = &[
    ("id", "uuid"),
    ("created_at", "timestamp with time zone"),
    ("updated_at", "timestamp with time zone"),
    ("deleted_at", "timestamp with time zone"),
    ("data", "jsonb"),
];

/// Canonical column affinities for SQLite resource tables (`PRAGMA table_info`).
pub const STANDARD_COLUMNS_SQLITE: &[(&str, &str)] = &[
    ("id", "TEXT"),
    ("created_at", "TEXT"),
    ("updated_at", "TEXT"),
    ("deleted_at", "TEXT"),
    ("data", "TEXT"),
];

/// The prefix on every table Charter creates for itself. Resource data tables
/// are named verbatim, so this is what keeps the two namespaces apart.
pub const RESERVED_TABLE_PREFIX: &str = "metadata_";

/// Pool size used when [`ConnectOptions`] doesn't override it.
pub const DEFAULT_MAX_CONNECTIONS: u32 = 10;

/// Default file URL used by `charter dev` when `DATABASE_URL` is unset.
pub const DEFAULT_DEV_SQLITE_URL: &str = "sqlite:./charter.db";

/// Everything [`connect`] needs to open a pool. Callers resolve these
/// (`charter serve` from env vars, tests from a container URL) and pass
/// the result in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOptions {
    /// Connection URL (`postgres://…` / `postgresql://…` / `sqlite:…`).
    pub url: String,
    /// Maximum pooled connections.
    pub max_connections: u32,
    /// Postgres `statement_timeout` in milliseconds, applied to every
    /// connection in the pool. `None` leaves the server's own default in
    /// effect (usually no timeout). Ignored for SQLite.
    pub statement_timeout_ms: Option<u64>,
    /// How long opening the first connection may take before giving up.
    /// `None` leaves sqlx's default (30 seconds) in effect.
    pub connect_timeout: Option<Duration>,
}

impl ConnectOptions {
    /// Options for `url` with [`DEFAULT_MAX_CONNECTIONS`] and no statement timeout.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            max_connections: DEFAULT_MAX_CONNECTIONS,
            statement_timeout_ms: None,
            connect_timeout: None,
        }
    }

    /// Override the pool size.
    #[must_use]
    pub const fn with_max_connections(mut self, max_connections: u32) -> Self {
        self.max_connections = max_connections;
        self
    }

    /// Cap how long a single statement may run before Postgres cancels it —
    /// a backstop against runaway queries (e.g. deep-offset pagination)
    /// holding a connection indefinitely. No effect on SQLite.
    #[must_use]
    pub const fn with_statement_timeout_ms(mut self, statement_timeout_ms: u64) -> Self {
        self.statement_timeout_ms = Some(statement_timeout_ms);
        self
    }

    /// Give up on opening a connection after `connect_timeout`, for callers
    /// like a health probe that would rather fail fast than wait out sqlx's
    /// default.
    #[must_use]
    pub const fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = Some(connect_timeout);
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

/// Which backend `url` selects, from its scheme.
///
/// # Errors
///
/// [`Error::UnsupportedScheme`] when the scheme is not postgres/postgresql/sqlite.
pub fn dialect_for_url(url: &str) -> Result<Dialect> {
    let scheme = url
        .split_once(':')
        .map_or("", |(scheme, _)| scheme)
        .to_ascii_lowercase();
    match scheme.as_str() {
        "postgres" | "postgresql" => Ok(Dialect::Postgres),
        "sqlite" => Ok(Dialect::Sqlite),
        other => Err(Error::UnsupportedScheme(other.to_owned())),
    }
}

/// Open a pool from explicit [`ConnectOptions`]. The returned pool is cheap
/// to clone and shared by Manager / Database / queue / ledger backends.
pub async fn connect(options: &ConnectOptions) -> Result<Pool> {
    match dialect_for_url(&options.url)? {
        Dialect::Postgres => connect_postgres(options).await.map(Pool::Postgres),
        Dialect::Sqlite => connect_sqlite(options).await.map(Pool::Sqlite),
    }
}

async fn connect_postgres(options: &ConnectOptions) -> Result<PgPool> {
    let mut connect_options: PgConnectOptions = options.url.parse()?;
    if let Some(timeout_ms) = options.statement_timeout_ms {
        connect_options = connect_options.options([("statement_timeout", timeout_ms)]);
    }

    let mut pool_options = PgPoolOptions::new().max_connections(options.max_connections);
    if let Some(connect_timeout) = options.connect_timeout {
        pool_options = pool_options.acquire_timeout(connect_timeout);
    }

    pool_options
        .connect_with(connect_options)
        .await
        .map_err(Into::into)
}

async fn connect_sqlite(options: &ConnectOptions) -> Result<SqlitePool> {
    ensure_sqlite_parent_dir(&options.url)?;

    let connect_options: SqliteConnectOptions = options.url.parse()?;
    let connect_options = connect_options.create_if_missing(true).foreign_keys(true);

    let mut pool_options = SqlitePoolOptions::new().max_connections(options.max_connections);
    if let Some(connect_timeout) = options.connect_timeout {
        pool_options = pool_options.acquire_timeout(connect_timeout);
    }

    // WAL lets readers proceed while a writer holds the lock — still one
    // writer, which matches Charter's single-process SQLite model.
    pool_options = pool_options.after_connect(|conn, _meta| {
        Box::pin(async move {
            sqlx::query("PRAGMA journal_mode = WAL")
                .execute(&mut *conn)
                .await?;
            Ok(())
        })
    });

    pool_options
        .connect_with(connect_options)
        .await
        .map_err(Into::into)
}

/// Create parent directories for a file-backed SQLite URL when needed.
fn ensure_sqlite_parent_dir(url: &str) -> Result<()> {
    let Some(path) = sqlite_file_path(url) else {
        return Ok(());
    };
    if path == Path::new(":memory:") || path.as_os_str().is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent).map_err(|err| {
            Error::Internal(format!(
                "could not create directory for SQLite database `{}`: {err}",
                parent.display()
            ))
        })?;
    }
    Ok(())
}

/// Extract a filesystem path from a `sqlite:` / `sqlite://` URL, or `None`
/// for memory / empty URLs.
fn sqlite_file_path(url: &str) -> Option<&Path> {
    let rest = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))?;
    let rest = rest.split_once(['?', '#']).map_or(rest, |(head, _)| head);
    if rest.is_empty() || rest == ":memory:" || rest == "//:memory:" {
        return None;
    }
    // `sqlite:///abs/path` → `/abs/path`; `sqlite://./rel` / `sqlite:./rel` → `./rel`
    let path = rest.strip_prefix("//").unwrap_or(rest);
    Some(Path::new(path))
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
        assert_eq!(opts.statement_timeout_ms, None);
        assert_eq!(opts.connect_timeout, None);
    }

    #[test]
    fn with_max_connections_overrides_the_default() {
        let opts = ConnectOptions::new(URL).with_max_connections(32);
        assert_eq!(opts.max_connections, 32);
        assert_eq!(opts.url, URL);
    }

    #[test]
    fn with_statement_timeout_ms_sets_the_field() {
        let opts = ConnectOptions::new(URL).with_statement_timeout_ms(5_000);
        assert_eq!(opts.statement_timeout_ms, Some(5_000));
        assert_eq!(opts.url, URL);
    }

    #[test]
    fn with_connect_timeout_sets_the_field() {
        let opts = ConnectOptions::new(URL).with_connect_timeout(Duration::from_secs(5));
        assert_eq!(opts.connect_timeout, Some(Duration::from_secs(5)));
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

    #[test]
    fn dialect_for_url_recognizes_supported_schemes() {
        assert_eq!(
            dialect_for_url("postgres://localhost/db").unwrap(),
            Dialect::Postgres
        );
        assert_eq!(
            dialect_for_url("postgresql://localhost/db").unwrap(),
            Dialect::Postgres
        );
        assert_eq!(
            dialect_for_url("sqlite:./charter.db").unwrap(),
            Dialect::Sqlite
        );
        assert_eq!(
            dialect_for_url("sqlite://./charter.db").unwrap(),
            Dialect::Sqlite
        );
        assert!(matches!(
            dialect_for_url("mysql://localhost/db"),
            Err(Error::UnsupportedScheme(_))
        ));
    }

    #[test]
    fn sqlite_file_path_extracts_relative_and_absolute() {
        assert_eq!(
            sqlite_file_path("sqlite:./charter.db"),
            Some(Path::new("./charter.db"))
        );
        assert_eq!(
            sqlite_file_path("sqlite:///tmp/charter.db"),
            Some(Path::new("/tmp/charter.db"))
        );
        assert_eq!(sqlite_file_path("sqlite::memory:"), None);
    }
}
