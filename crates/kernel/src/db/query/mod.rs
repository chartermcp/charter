//! Parameterized SQL builders for the standard-shape data tables, driven by a
//! [`DbListQuery`] (value types in [`crate::db::list_query`]) plus an optional
//! row-scope predicate set. This module only ever sees identifiers it
//! whitelist-checks and binds every value as a sqlx parameter — no path from
//! raw user input into a SQL fragment.

pub(crate) mod postgres;
pub(crate) mod sqlite;

pub(crate) use postgres::{
    run_count, run_delete, run_list, run_scope_admits, run_scope_rejects_any, run_update,
};
