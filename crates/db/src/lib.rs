use std::env;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

mod name;

pub use name::safe_table_name;
pub use sqlx::PgPool as Pool;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("environment variable {0} is not set")]
    EnvMissing(&'static str),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Expected shape of every managed table: column name + Postgres data type as
/// reported by `information_schema.columns.data_type`.
pub const STANDARD_COLUMNS: &[(&str, &str)] = &[
    ("id", "uuid"),
    ("created_at", "timestamp with time zone"),
    ("updated_at", "timestamp with time zone"),
    ("deleted_at", "timestamp with time zone"),
    ("data", "jsonb"),
];

/// Open a pool using `DATABASE_URL`. `DATABASE_MAX_CONNECTIONS` is honored if
/// set (defaults to 10).
pub async fn connect_from_env() -> Result<PgPool> {
    let url = env::var("DATABASE_URL").map_err(|_| Error::EnvMissing("DATABASE_URL"))?;
    let max_conns: u32 = env::var("DATABASE_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let pool = PgPoolOptions::new()
        .max_connections(max_conns)
        .connect(&url)
        .await?;
    Ok(pool)
}

/// True if a table with the (truncated) name exists in the current schema.
pub async fn table_exists(pool: &PgPool, name: &str) -> Result<bool> {
    let safe = safe_table_name(name);
    let (exists,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (
             SELECT 1 FROM information_schema.tables
             WHERE table_schema = current_schema()
               AND table_name = $1
         )",
    )
    .bind(&safe)
    .fetch_one(pool)
    .await?;
    Ok(exists)
}

/// True if the table exists and every column in `STANDARD_COLUMNS` is present
/// with the expected data type.
pub async fn table_is_current(pool: &PgPool, name: &str) -> Result<bool> {
    let safe = safe_table_name(name);
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT column_name, data_type
         FROM information_schema.columns
         WHERE table_schema = current_schema()
           AND table_name = $1",
    )
    .bind(&safe)
    .fetch_all(pool)
    .await?;

    if rows.is_empty() {
        return Ok(false);
    }

    for (expected_col, expected_ty) in STANDARD_COLUMNS {
        let Some((_, actual_ty)) = rows.iter().find(|(c, _)| c == expected_col) else {
            return Ok(false);
        };
        if actual_ty != expected_ty {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Create the table if it doesn't already exist, using the standard column
/// shape. Returns the (possibly truncated) table name that was used.
pub async fn ensure_table(pool: &PgPool, name: &str) -> Result<String> {
    let safe = safe_table_name(name);
    let sql = format!(
        r#"CREATE TABLE IF NOT EXISTS "{safe}" (
            id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            created_at  timestamptz NOT NULL DEFAULT now(),
            updated_at  timestamptz NOT NULL DEFAULT now(),
            deleted_at  timestamptz,
            data        jsonb NOT NULL DEFAULT '{{}}'::jsonb
        )"#
    );
    sqlx::query(&sql).execute(pool).await?;
    Ok(safe)
}
