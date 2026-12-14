//! Permission resolution, filter matching, and write checks.

mod checks;
mod error;
mod filters;
mod parse;
mod resolve;
mod types;

pub use checks::apply_checks;
pub use error::{ApplyChecksError, AuthzError};
pub use filters::{FilterMatch, SqlFilter, filters_to_sql, row_matches};
pub use parse::{ALL_FIELDS, grants_all_fields, parse_checks, parse_fields, parse_filters};
pub use resolve::{Claims, ParsedPermission, ResolvedPermission, merge, resolve_for_user};
pub use types::{Action, Check, CompareOp, Expected, Filter, RefTable};
