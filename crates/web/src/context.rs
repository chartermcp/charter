//! Per-request resource context built by the `resource_context` middleware
//! and consumed by the dynamic resource handlers/service via
//! `axum::Extension<ResourceContext>`.

use axum::http::Method;
use db::{FieldRow, ResourceRow};
use serde_json::Value;

/// Action derived from the request's HTTP verb (and, for `/import`,
/// path-suffix override applied in the middleware). The string form matches
/// the values stored in `permissions.action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Read,
    Create,
    Update,
    Delete,
    /// Bulk-import action, only selected by the `/import` sub-route. Distinct
    /// from `Create` so a role can be allowed to write rows one at a time
    /// without being allowed to upload a CSV.
    Import,
}

impl Action {
    /// `None` for verbs that don't map to a CRUD action (HEAD, OPTIONS, …).
    /// The middleware turns that into a 405. `Import` is selected later by
    /// the middleware based on the matched route path, not the HTTP verb.
    pub(crate) const fn from_method(method: &Method) -> Option<Self> {
        Some(match *method {
            Method::GET => Self::Read,
            Method::POST => Self::Create,
            Method::PUT | Method::PATCH => Self::Update,
            Method::DELETE => Self::Delete,
            _ => return None,
        })
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Import => "import",
        }
    }
}

/// Resolved, role-scoped view of the resource targeted by the current
/// request. The middleware builds one of these and pushes it onto
/// `request.extensions_mut()`; handlers pull it out with `Extension<Self>`.
#[derive(Debug, Clone)]
pub(crate) struct ResourceContext {
    pub(crate) resource: ResourceRow,
    pub(crate) action: Action,
    pub(crate) role: String,
    /// `resource.fields` ∩ `permission.fields` (the rows whose `name` appears
    /// in the matched permission's allowed-fields list).
    pub(crate) allowed_fields: Vec<FieldRow>,
    pub(crate) filters: Option<Value>,
    /// Row-level check array from the matched permission. Carried for parity
    /// with the registry shape; not consumed by the current handlers.
    #[allow(dead_code)]
    pub(crate) checks: Option<Value>,
}
