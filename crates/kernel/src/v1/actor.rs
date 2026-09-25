//! Caller identity for the `/v1` data plane.
//!
//! Server auth resolves cookies / API keys into this shape before the
//! resource middleware stashes it on the request.

use serde_json::Value;
use uuid::Uuid;

use crate::registry::authz::Claims;

/// Whoever is making the request, after credential resolution.
#[derive(Debug, Clone)]
pub struct Actor {
    /// Acting user id (`claim: "id"`).
    pub user_id: Uuid,
    /// Role matched against `metadata_permissions.role`.
    pub role: Option<String>,
    /// Display label for audit records.
    pub label: String,
}

impl Actor {
    /// `(kind, id)` for audit records.
    #[must_use]
    pub const fn identity(&self) -> (&'static str, Uuid) {
        ("user", self.user_id)
    }
}

impl Claims for Actor {
    fn resolve(&self, claim: &str) -> Option<Value> {
        match claim {
            "id" => Some(Value::String(self.user_id.to_string())),
            other => {
                tracing::warn!(claim = other, "unknown permission claim — failing closed");
                None
            }
        }
    }
}

/// Extension type stashed by resource middleware for handlers.
#[derive(Clone)]
pub struct RequestActor(pub Option<Actor>);
