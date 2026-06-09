//! Best-effort audit logging for registry mutations.
//!
//! Each registry write handler calls [`record`] after a successful DB write.
//! The subject is the admin resolved by `require_admin` and stashed as a
//! [`ledger::Actor`] in the request extensions. Ledger failures are logged and
//! swallowed — auditing must never turn a successful write into an error.

use db::Pool;
use ledger::{Actor, AppendRecord, Entity, Ledger, PostgresLedger};
use serde_json::{Value, json};
use uuid::Uuid;

/// Append an audit entry for a registry mutation.
///
/// `action` is the entity-typed event (e.g. `"resource.created"`), `object` the
/// affected row, and `after` its serialized state (`None` for deletes, which
/// only record the object id).
pub(crate) async fn record(
    pool: &Pool,
    actor: Option<Actor>,
    action: &str,
    object: Entity,
    after: Option<Value>,
) {
    let result = PostgresLedger::new(pool.clone())
        .append(AppendRecord {
            action: action.to_owned(),
            subject: actor.map(|a| a.0),
            object: Some(object),
            data: after.map(|v| json!({ "after": v })),
            ..Default::default()
        })
        .await;
    if let Err(err) = result {
        tracing::warn!(error = %err, action, "ledger append failed");
    }
}

/// The affected-record [`Entity`] for `kind` (e.g. `"resource"`) and `id`.
pub(crate) fn object(kind: &str, id: Uuid) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_string(),
        label: None,
    }
}
