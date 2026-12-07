//! Pool, structured database errors, and connect.

//! Shared persistence kernel: [`Pool`] (Postgres), the structured
//! [`Error`] type, and [`connect`]. Reads no environment variables itself —
//! callers resolve [`ConnectOptions`] and pass it in.

use std::time::Duration;

use sqlx::PgPool;
use sqlx::error::ErrorKind;
use sqlx::postgres::{PgConnectOptions, PgDatabaseError, PgPoolOptions};

/// Open Postgres connection pool.
///
/// Selected at runtime from a `postgres://` / `postgresql://` `DATABASE_URL`
/// — see [`connect`].
#[derive(Debug, Clone)]
pub struct Pool(PgPool);

impl Pool {
    /// Wrap an existing Postgres pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self(pool)
    }

    /// Borrow the underlying Postgres pool.
    #[must_use]
    pub const fn as_postgres(&self) -> &PgPool {
        &self.0
    }
}

impl From<PgPool> for Pool {
    fn from(pool: PgPool) -> Self {
        Self(pool)
    }
}

impl AsRef<PgPool> for Pool {
    fn as_ref(&self) -> &PgPool {
        &self.0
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
    /// `DATABASE_URL` used a scheme other than `postgres`/`postgresql`.
    #[error("unsupported DATABASE_URL scheme `{0}` (expected postgres or postgresql)")]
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

/// The prefix on every table Charter creates for itself. Resource data tables
/// are named verbatim, so this is what keeps the two namespaces apart.
pub const RESERVED_TABLE_PREFIX: &str = "metadata_";

/// Built-in read-only resource name for signed-up accounts (`metadata_users`).
/// Apps may still declare a separate `users` resource for profiles.
pub const AUTH_USERS_RESOURCE: &str = "auth_users";

/// True when `name` is the built-in auth account resource.
#[must_use]
pub fn is_auth_users_resource(name: &str) -> bool {
    name == AUTH_USERS_RESOURCE
}

/// Prefix for Charter-managed many-to-many junction tables. Not a user resource.
pub const RELATION_JUNCTION_PREFIX: &str = "rel_";

/// Pool size used when [`ConnectOptions`] doesn't override it.
pub const DEFAULT_MAX_CONNECTIONS: u32 = 10;

/// Everything [`connect`] needs to open a pool. Callers resolve these
/// (`charter serve` from env vars, tests from a container URL) and pass
/// the result in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOptions {
    /// Connection URL (`postgres://…` / `postgresql://…`).
    pub url: String,
    /// Maximum pooled connections.
    pub max_connections: u32,
    /// Postgres `statement_timeout` in milliseconds, applied to every
    /// connection in the pool. `None` leaves the server's own default in
    /// effect (usually no timeout).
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
    /// holding a connection indefinitely.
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

/// Reject non-Postgres URL schemes before sqlx parses the connection string.
///
/// # Errors
///
/// [`Error::UnsupportedScheme`] when the scheme is not postgres/postgresql.
pub fn require_postgres_url(url: &str) -> Result<()> {
    let scheme = url
        .split_once(':')
        .map_or("", |(scheme, _)| scheme)
        .to_ascii_lowercase();
    match scheme.as_str() {
        "postgres" | "postgresql" => Ok(()),
        other => Err(Error::UnsupportedScheme(other.to_owned())),
    }
}

/// Open a pool from explicit [`ConnectOptions`]. The returned pool is cheap
/// to clone and shared by Manager / Database / queue / ledger backends.
pub async fn connect(options: &ConnectOptions) -> Result<Pool> {
    require_postgres_url(&options.url)?;
    connect_postgres(options).await.map(Pool::new)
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

    pool_options.connect_with(connect_options).await.map_err(Into::into)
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
        assert_eq!(ConnectOptions::from(URL.to_owned()), ConnectOptions::new(URL));
    }

    #[test]
    fn require_postgres_url_accepts_supported_schemes() {
        assert!(require_postgres_url("postgres://localhost/db").is_ok());
        assert!(require_postgres_url("postgresql://localhost/db").is_ok());
        assert!(matches!(
            require_postgres_url("sqlite:./charter.db"),
            Err(Error::UnsupportedScheme(_))
        ));
        assert!(matches!(
            require_postgres_url("mysql://localhost/db"),
            Err(Error::UnsupportedScheme(_))
        ));
    }
}
