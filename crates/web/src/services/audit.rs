//! Best-effort audit logging for mutations, unified over the `Arc<dyn Ledger>`
//! port (replacing the former `metadata` crate's `PostgresLedger`-on-`Pool`
//! path and the `api` crate's inline helper).
//!
//! Ledger failures are logged and swallowed — auditing must never turn a
//! successful write into an error.

use std::sync::Arc;

use ledger::{Actor, AppendRecord, Entity, Ledger};
use serde_json::{Value, json};
use uuid::Uuid;

/// Append a fully-built audit record, logging (but not propagating) failures.
/// Used by the dynamic [`resource`](super::resource) service, which builds
/// richer `before`/`after` payloads.
pub(crate) async fn append(ledger: &Arc<dyn Ledger>, rec: AppendRecord) {
    let action = rec.action.clone();
    if let Err(err) = ledger.append(rec).await {
        tracing::warn!(error = %err, action, "ledger append failed");
    }
}

/// Append an audit entry for a registry mutation.
///
/// `action` is the entity-typed event (e.g. `"resource.created"`), `object` the
/// affected row, and `after` its serialized state (`None` for deletes, which
/// only record the object id).
pub(crate) async fn record(
    ledger: &Arc<dyn Ledger>,
    actor: Option<Actor>,
    action: &str,
    object: Entity,
    after: Option<Value>,
) {
    append(
        ledger,
        AppendRecord {
            action: action.to_owned(),
            subject: actor.map(|a| a.0),
            object: Some(object),
            data: after.map(|v| json!({ "after": v })),
            ..Default::default()
        },
    )
    .await;
}

/// The affected-record [`Entity`] for `kind` (e.g. `"resource"`) and `id`.
pub(crate) fn object(kind: &str, id: Uuid) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_string(),
        label: None,
    }
}
