//! Per-request resource context built by the `resource_context` middleware
//! and consumed by the dynamic resource handlers/service via
//! `axum::Extension<ResourceContext>`.

use axum::http::Method;
use db::{FieldRow, ResourceRow};
use serde_json::Value;

/// Action derived from the request's HTTP verb. String form matches the
/// values stored in `permissions.action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Read,
    Create,
    Update,
    Delete,
    /// Only selected by the `/import` sub-route; distinct from `Create` so a
    /// role can write rows one at a time without uploading a CSV.
    Import,
}

impl Action {
    /// `None` for verbs with no CRUD mapping (HEAD, OPTIONS, …) — the
    /// middleware turns that into a 405.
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
/// request, pushed onto `request.extensions_mut()` by the middleware.
#[derive(Debug, Clone)]
pub(crate) struct ResourceContext {
    pub(crate) resource: ResourceRow,
    pub(crate) action: Action,
    pub(crate) role: String,
    /// `resource.fields` ∩ `permission.fields`.
    pub(crate) allowed_fields: Vec<FieldRow>,
    pub(crate) filters: Option<Value>,
    /// Server-injected write values (e.g. stamping `author_id` to the
    /// caller), enforced by [`crate::services::resource::checks`].
    pub(crate) checks: Option<Value>,
}
