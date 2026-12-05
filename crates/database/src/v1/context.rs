//! Per-request resource context built by the server's `resource_context`
//! middleware and consumed by the dynamic resource handlers/service.

use serde_json::Value;

use crate::db::{DbFilter, ResourceField, ResourceRow};

/// `(role, action)` → `PermissionRow` matching. Re-exported so callers name it
/// as `v1::Action`.
pub use crate::registry::authz::Action;

/// Which rows of the resource the caller may touch.
#[derive(Debug, Clone)]
pub enum RowScope {
    /// The permission has no `filters` — every live row is in scope.
    AllowAll,
    /// The `filters` can never be satisfied — no row is in scope.
    MatchNone,
    Filters(Vec<DbFilter>),
}

/// Resolved, role-scoped view of the resource targeted by the current request.
#[derive(Debug, Clone)]
pub struct ResourceContext {
    pub resource: ResourceRow,
    pub action: Action,
    pub role: String,
    /// `resource.fields` ∩ `permission.fields`.
    pub allowed_fields: Vec<ResourceField>,
    pub row_scope: RowScope,
    /// Server-injected write values (e.g. stamping `author_id` to the caller).
    pub checks: Option<Value>,
}
