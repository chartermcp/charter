//! Caller identity for the `/v1` data plane.
//!
//! Server auth resolves cookies / API keys into this shape before the
//! resource middleware stashes it on the request. Resource MCP HTTP uses the
//! same type via [`scope_actor`] so tool handlers see the caller's identity.

use std::future::Future;

use serde_json::Value;
use uuid::Uuid;

use crate::registry::authz::Claims;

tokio::task_local! {
    static CURRENT_ACTOR: Actor;
}

/// Run `future` with `actor` visible to [`current_actor`] on this task.
pub async fn scope_actor<F>(actor: Actor, future: F) -> F::Output
where
    F: Future,
{
    CURRENT_ACTOR.scope(actor, future).await
}

/// The [`Actor`] [`scope_actor`] installed on this task, if any.
#[must_use]
pub fn current_actor() -> Option<Actor> {
    CURRENT_ACTOR.try_with(Clone::clone).ok()
}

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
