//! Per-request resource context built by the `resource_context` middleware
//! and consumed by the dynamic resource handlers/service via
//! `axum::Extension<ResourceContext>`.

use axum::http::Method;
use kernel::db::{DbFilter, ResourceField, ResourceRow};
use serde_json::Value;

/// `(role, action)` → `PermissionRow` matching, shared with the MCP tool
/// surface via `kernel::registry::authz` so the two front doors can't drift on what
/// a role is allowed to do. Re-exported here so the rest of `server` names it
/// as `context::Action`, same as before the move.
pub(crate) use kernel::registry::authz::Action;

/// Map an HTTP verb to the [`Action`] it authorizes, or `None` for verbs with
/// no CRUD mapping (HEAD, OPTIONS, …) — the middleware turns that into a 405.
///
/// Kept here rather than on `Action` itself: `Action` lives in `registry`,
/// which must not depend on `axum::http::Method`.
pub(crate) const fn action_from_method(method: &Method) -> Option<Action> {
    Some(match *method {
        Method::GET => Action::Read,
        Method::POST => Action::Create,
        Method::PUT | Method::PATCH => Action::Update,
        Method::DELETE => Action::Delete,
        _ => return None,
    })
}

/// Which rows of the resource the caller may touch, resolved once by the
/// middleware from the permission's `filters` and enforced in SQL on every
/// path.
///
/// A row missing the scoped key never satisfies `neq`/`nin`. `is_null` matches
/// an absent key as well as a stored JSON `null`, and `is_not_null` is exactly
/// that negated.
#[derive(Debug, Clone)]
pub(crate) enum RowScope {
    /// The permission has no `filters` — every live row is in scope.
    AllowAll,
    /// The `filters` can never be satisfied (malformed, unknown field, or a
    /// claim this caller can't resolve) — no row is in scope.
    MatchNone,
    Filters(Vec<DbFilter>),
}

/// Resolved, role-scoped view of the resource targeted by the current
/// request, pushed onto `request.extensions_mut()` by the middleware.
#[derive(Debug, Clone)]
pub(crate) struct ResourceContext {
    pub(crate) resource: ResourceRow,
    pub(crate) action: Action,
    pub(crate) role: String,
    /// `resource.fields` ∩ `permission.fields`.
    pub(crate) allowed_fields: Vec<ResourceField>,
    pub(crate) row_scope: RowScope,
    /// Server-injected write values (e.g. stamping `author_id` to the
    /// caller), enforced by [`crate::services::resource::checks`].
    pub(crate) checks: Option<Value>,
}
