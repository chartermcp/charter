//! Thin [`Actor`](crate::v1::Actor)-aware adapter over [`crate::registry::authz`].

use serde_json::Value;

use crate::db::ResourceField;
use crate::registry::authz;
use crate::v1::Actor;

pub use crate::registry::authz::{DbFilterOutcome, pick_permission, project_fields};

/// Look up what a `claim:` in a permission filter/check refers to.
pub(super) fn resolve_claim(claim: &str, actor: Option<&Actor>) -> Option<Value> {
    let claims = actor.map(|p| -> &dyn authz::Claims { p });
    authz::resolve_claim(claim, claims)
}

/// Translate a permission's `filters` into SQL predicates for this caller.
#[must_use]
pub fn filters_to_db(
    filters: Option<&Value>,
    actor: Option<&Actor>,
    fields: &[ResourceField],
) -> DbFilterOutcome {
    let claims = actor.map(|p| -> &dyn authz::Claims { p });
    authz::filters_to_db(filters, claims, fields)
}
