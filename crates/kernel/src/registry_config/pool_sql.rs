//! Dialect-neutral sqlx helpers over [`crate::db::Pool`].
//!
//! SQLite binds UUIDs as 16-byte BLOBs by default; Charter stores them as
//! dashed TEXT so FK joins and the `Database::execute` JSON path stay
//! consistent. [`SqliteParam`] rewrites binds on the SQLite arm only.

use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

/// Convert a bind value for the SQLite driver (UUIDs → dashed TEXT, JSON → text).
pub(crate) trait SqliteParam {
    type Out: for<'q> sqlx::Encode<'q, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite> + Send;
    fn sqlite_param(self) -> Self::Out;
}

impl SqliteParam for Uuid {
    type Out = String;
    fn sqlite_param(self) -> String {
        self.to_string()
    }
}

impl SqliteParam for &Uuid {
    type Out = String;
    fn sqlite_param(self) -> String {
        self.to_string()
    }
}

impl SqliteParam for String {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for &String {
    type Out = String;
    fn sqlite_param(self) -> String {
        self.clone()
    }
}

impl SqliteParam for &str {
    type Out = String;
    fn sqlite_param(self) -> String {
        self.to_owned()
    }
}

impl SqliteParam for bool {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for i32 {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for i64 {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for DateTime<Utc> {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for Value {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        match self {
            Self::Null => None,
            other @ (Self::Bool(_)
            | Self::Number(_)
            | Self::String(_)
            | Self::Array(_)
            | Self::Object(_)) => Some(other.to_string()),
        }
    }
}

impl SqliteParam for &Value {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        match self {
            Value::Null => None,
            other @ (Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_)
            | Value::Object(_)) => Some(other.to_string()),
        }
    }
}

impl SqliteParam for Option<String> {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for &Option<String> {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        self.clone()
    }
}

impl SqliteParam for Option<Value> {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        match self {
            None | Some(Value::Null) => None,
            Some(other) => Some(other.to_string()),
        }
    }
}

impl SqliteParam for &Option<Value> {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        match self {
            None | Some(Value::Null) => None,
            Some(other) => Some(other.to_string()),
        }
    }
}

impl SqliteParam for Option<DateTime<Utc>> {
    type Out = Self;
    fn sqlite_param(self) -> Self {
        self
    }
}

impl SqliteParam for &Option<DateTime<Utc>> {
    type Out = Option<DateTime<Utc>>;
    fn sqlite_param(self) -> Option<DateTime<Utc>> {
        *self
    }
}

impl SqliteParam for Option<Uuid> {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        self.map(|id| id.to_string())
    }
}

impl SqliteParam for &Option<Uuid> {
    type Out = Option<String>;
    fn sqlite_param(self) -> Option<String> {
        self.map(|id| id.to_string())
    }
}

/// A UUID as Charter stores it: Postgres `uuid`, SQLite dashed text.
///
/// sqlx's `Uuid` decode on SQLite only accepts a 16-byte blob. Rows written
/// by this crate and by `kernel::db` are text, so export has to read that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DbUuid(pub Uuid);

impl From<DbUuid> for Uuid {
    fn from(value: DbUuid) -> Self {
        value.0
    }
}

impl sqlx::Type<sqlx::Postgres> for DbUuid {
    fn type_info() -> <sqlx::Postgres as sqlx::Database>::TypeInfo {
        <Uuid as sqlx::Type<sqlx::Postgres>>::type_info()
    }

    fn compatible(ty: &<sqlx::Postgres as sqlx::Database>::TypeInfo) -> bool {
        <Uuid as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl sqlx::Type<sqlx::Sqlite> for DbUuid {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }

    fn compatible(ty: &<sqlx::Sqlite as sqlx::Database>::TypeInfo) -> bool {
        <String as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for DbUuid {
    fn decode(
        value: <sqlx::Postgres as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(<Uuid as sqlx::Decode<sqlx::Postgres>>::decode(value)?))
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for DbUuid {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, sqlx::error::BoxDynError> {
        let text = <String as sqlx::Decode<sqlx::Sqlite>>::decode(value)?;
        Ok(Self(Uuid::parse_str(&text)?))
    }
}

/// Fetch all rows; each `$bind` is applied on both dialect arms.
macro_rules! pool_query_as {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            match $pool {
                crate::db::Pool::Postgres(pg) => {
                    ::sqlx::query_as($sql)$(.bind($bind))*.fetch_all(pg).await
                }
                crate::db::Pool::Sqlite(sq) => {
                    ::sqlx::query_as($sql)$(.bind($crate::registry_config::pool_sql::SqliteParam::sqlite_param($bind)))*
                        .fetch_all(sq)
                        .await
                }
            }
        }
    };
}

/// Fetch an optional row.
macro_rules! pool_query_as_optional {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            match $pool {
                crate::db::Pool::Postgres(pg) => {
                    ::sqlx::query_as($sql)$(.bind($bind))*.fetch_optional(pg).await
                }
                crate::db::Pool::Sqlite(sq) => {
                    ::sqlx::query_as($sql)$(.bind($crate::registry_config::pool_sql::SqliteParam::sqlite_param($bind)))*
                        .fetch_optional(sq)
                        .await
                }
            }
        }
    };
}

/// Execute a statement; yields `rows_affected`.
macro_rules! pool_execute {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            match $pool {
                crate::db::Pool::Postgres(pg) => ::sqlx::query($sql)$(.bind($bind))*
                    .execute(pg)
                    .await
                    .map(|r| r.rows_affected()),
                crate::db::Pool::Sqlite(sq) => ::sqlx::query($sql)$(.bind($crate::registry_config::pool_sql::SqliteParam::sqlite_param($bind)))*
                    .execute(sq)
                    .await
                    .map(|r| r.rows_affected()),
            }
        }
    };
}

pub(crate) use pool_execute;
pub(crate) use pool_query_as;
pub(crate) use pool_query_as_optional;
