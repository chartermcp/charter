use std::env;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

mod client;
mod manager;
mod name;
mod record;

pub use client::Client;
pub use manager::Manager;
pub use name::safe_table_name;
pub use record::Record;
pub use sqlx::PgPool as Pool;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("environment variable {0} is not set")]
    EnvMissing(&'static str),
    #[error("invalid jsonb key or path: {0}")]
    InvalidJsonKey(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Canonical column shape (name, `information_schema.columns.data_type`).
pub const STANDARD_COLUMNS: &[(&str, &str)] = &[
    ("id", "uuid"),
    ("created_at", "timestamp with time zone"),
    ("updated_at", "timestamp with time zone"),
    ("deleted_at", "timestamp with time zone"),
    ("data", "jsonb"),
];

/// Open a pool from `DATABASE_URL`. `DATABASE_MAX_CONNECTIONS` is honored if
/// set (defaults to 10). The returned pool is cheap to clone and is shared by
/// `Manager` and `Client`.
pub async fn connect_from_env() -> Result<PgPool> {
    let url = env::var("DATABASE_URL").map_err(|_| Error::EnvMissing("DATABASE_URL"))?;
    let max_conns: u32 = env::var("DATABASE_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    PgPoolOptions::new()
        .max_connections(max_conns)
        .connect(&url)
        .await
        .map_err(Into::into)
}
