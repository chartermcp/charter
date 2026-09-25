//! Thin `Principal`-aware adapter over `kernel::registry::authz`, the shared home for
//! the `(role, action)` → `PermissionRow` lookup, field projection, and
//! translating row-level `filters` into SQL. Keeps the call sites in [`super`],
//! [`super::checks`], and [`crate::middleware::resource_context`] free of the
//! `&dyn Claims` cast while the actual logic lives where the MCP tool surface
//! can reuse it too.

use kernel::db::ResourceField;
use kernel::registry::authz;
use serde_json::Value;

use crate::handlers::auth::principal::Principal;

pub(crate) use kernel::registry::authz::{DbFilterOutcome, pick_permission, project_fields};

/// Look up what a `claim:` in a permission filter/check refers to, as a UUID
/// string, via [`Principal`]'s [`authz::Claims`] impl.
pub(super) fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let claims = principal.map(|p| -> &dyn authz::Claims { p });
    authz::resolve_claim(claim, claims)
}

/// Translate a permission's `filters` into the SQL predicates that scope every
/// read and write for this caller. `fields` supplies each clause's comparison
/// type and should be the resource's full field list, not just the readable
/// ones.
pub(crate) fn filters_to_db(
    filters: Option<&Value>,
    principal: Option<&Principal>,
    fields: &[ResourceField],
) -> DbFilterOutcome {
    let claims = principal.map(|p| -> &dyn authz::Claims { p });
    authz::filters_to_db(filters, claims, fields)
}
