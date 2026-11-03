//! sqlx helpers over [`crate::db::Pool`].

use uuid::Uuid;

/// A UUID as Charter stores it in Postgres.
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

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for DbUuid {
    fn decode(
        value: <sqlx::Postgres as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(<Uuid as sqlx::Decode<sqlx::Postgres>>::decode(value)?))
    }
}

/// Fetch all rows.
macro_rules! pool_query_as {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            ::sqlx::query_as($sql)$(.bind($bind))*.fetch_all(($pool).as_postgres()).await
        }
    };
}

/// Fetch an optional row.
macro_rules! pool_query_as_optional {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            ::sqlx::query_as($sql)$(.bind($bind))*.fetch_optional(($pool).as_postgres()).await
        }
    };
}

/// Execute a statement; yields `rows_affected`.
macro_rules! pool_execute {
    ($pool:expr, $sql:expr $(, $bind:expr)* $(,)?) => {
        async {
            ::sqlx::query($sql)$(.bind($bind))*
                .execute(($pool).as_postgres())
                .await
                .map(|r| r.rows_affected())
        }
    };
}

pub(crate) use pool_execute;
pub(crate) use pool_query_as;
pub(crate) use pool_query_as_optional;
