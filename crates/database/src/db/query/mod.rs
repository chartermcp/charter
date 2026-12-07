//! Parameterized SQL builders for the standard-shape data tables, driven by a
//! [`DbListQuery`] (value types in [`crate::db::list_query`]) plus an optional
//! row-scope predicate set. This module only ever sees identifiers it
//! whitelist-checks and binds every value as a sqlx parameter — no path from
//! raw user input into a SQL fragment.

pub(crate) mod postgres;
#[cfg(test)]
mod scope_precheck_tests;

pub(crate) use postgres::{
    run_count, run_delete, run_list, run_lock_live, run_scope_admits, run_scope_rejects_any, run_update,
};

use crate::db::list_query::is_safe_field_name;
use crate::db::{DatabaseError, DatabaseResult, DbRead};

/// Reject any name the read builder would inline into SQL. Field names, join
/// aliases, and foreign-key keys are identifiers, not bound values.
pub(crate) fn check_read(read: &DbRead) -> DatabaseResult<()> {
    for filter in &read.filters {
        if !is_safe_field_name(&filter.field) {
            return Err(DatabaseError::InvalidJsonKey(filter.field.clone()));
        }
    }
    if let Some(sort) = &read.sort
        && !is_safe_field_name(&sort.field)
    {
        return Err(DatabaseError::InvalidJsonKey(sort.field.clone()));
    }
    for field in &read.fields {
        if !is_safe_field_name(field) {
            return Err(DatabaseError::InvalidJsonKey(field.clone()));
        }
    }
    for include in &read.includes {
        if !is_safe_field_name(&include.alias) {
            return Err(DatabaseError::InvalidJsonKey(include.alias.clone()));
        }
        if !is_safe_field_name(&include.parent) {
            return Err(DatabaseError::InvalidJsonKey(include.parent.clone()));
        }
        if !is_safe_field_name(&include.fk_field) {
            return Err(DatabaseError::InvalidJsonKey(include.fk_field.clone()));
        }
        for field in &include.fields {
            if !is_safe_field_name(field) {
                return Err(DatabaseError::InvalidJsonKey(field.clone()));
            }
        }
        for filter in &include.filters {
            if !is_safe_field_name(&filter.field) {
                return Err(DatabaseError::InvalidJsonKey(filter.field.clone()));
            }
        }
    }
    if !read.with_total && read.id.is_none() {
        return Err(DatabaseError::Internal("show read is missing an id".to_owned()));
    }
    Ok(())
}
