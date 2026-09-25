//! Best-effort audit logging for record mutations, over the `Arc<dyn Ledger>`
//! port.
//!
//! Ledger failures are logged and swallowed — auditing must never turn a
//! successful write into an error.

use std::sync::Arc;

use kernel::ledger::{AppendRecord, Ledger};

/// Append a fully-built audit record, logging (but not propagating) failures.
/// Used by the dynamic [`resource`](super::resource) service, which builds
/// richer `before`/`after` payloads.
pub(crate) async fn append(ledger: &Arc<dyn Ledger>, rec: AppendRecord) {
    let action = rec.action.clone();
    if let Err(err) = ledger.append(rec).await {
        tracing::warn!(error = %err, action, "ledger append failed");
    }
}
