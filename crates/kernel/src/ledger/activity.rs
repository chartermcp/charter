//! Best-effort audit appends. A failed write is logged and dropped so it
//! never turns a successful mutation into an error.

use std::future::Future;
use std::sync::Arc;

use serde_json::{Map, Value, json};

#[cfg(test)]
use crate::ledger::error::Result;
use crate::ledger::repository::{AppendRecord, Entity, Ledger};

tokio::task_local! {
    static CURRENT_ACTOR: Entity;
}

/// Run `future` with `actor` visible to [`current_actor`] on this task.
pub async fn scope_actor<F>(actor: Entity, future: F) -> F::Output
where
    F: Future,
{
    CURRENT_ACTOR.scope(actor, future).await
}

/// The actor [`scope_actor`] installed on this task, if the future is still
/// inside that scope.
#[must_use]
pub fn current_actor() -> Option<Entity> {
    CURRENT_ACTOR.try_with(Clone::clone).ok()
}

/// Who to name on ledger rows, and which ledger to append them to.
///
/// `source` is stored as `context.source` (`cli`, `http`, `console`, `mcp`,
/// `csv.import`). Callers put secrets nowhere in `data`.
#[derive(Clone)]
pub struct Activity {
    ledger: Arc<dyn Ledger>,
    subject: Entity,
    source: &'static str,
}

impl Activity {
    /// Record later appends as `subject`, tagged with `source`.
    #[must_use]
    pub fn new(ledger: Arc<dyn Ledger>, subject: Entity, source: &'static str) -> Self {
        Self {
            ledger,
            subject,
            source,
        }
    }

    /// Append one change. Ledger failures are logged and ignored.
    pub async fn record(&self, action: impl Into<String>, object: Entity, data: Value) {
        self.record_with(action, object, data, Value::Null).await;
    }

    /// [`Self::record`], merging `extra` object keys into `context`.
    ///
    /// A non-object `extra` is ignored. `source` is always set, and `extra`
    /// wins when it uses the same key.
    pub async fn record_with(
        &self,
        action: impl Into<String>,
        object: Entity,
        data: Value,
        extra: Value,
    ) {
        let action = action.into();
        let rec = AppendRecord {
            action: action.clone(),
            subject: Some(self.subject.clone()),
            object: Some(object),
            data: Some(data),
            context: Some(merge_source(self.source, extra)),
            ..Default::default()
        };
        if let Err(err) = self.ledger.append(rec).await {
            tracing::warn!(error = %err, %action, "ledger append failed");
        }
    }
}

fn merge_source(source: &str, extra: Value) -> Value {
    let mut context = Map::new();
    context.insert("source".to_owned(), json!(source));
    if let Value::Object(extra) = extra {
        context.extend(extra);
    }
    Value::Object(context)
}

/// Used by the unit tests below; kept crate-visible so the registry sqlite
/// test can share the error-swallowing contract without a second fake.
#[cfg(test)]
pub(crate) struct RecordingLedger {
    pub records: std::sync::Mutex<Vec<AppendRecord>>,
    fail: bool,
}

#[cfg(test)]
impl RecordingLedger {
    pub(crate) fn new() -> Self {
        Self {
            records: std::sync::Mutex::new(Vec::new()),
            fail: false,
        }
    }

    pub(crate) fn failing() -> Self {
        Self {
            records: std::sync::Mutex::new(Vec::new()),
            fail: true,
        }
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl Ledger for RecordingLedger {
    async fn append(&self, record: AppendRecord) -> Result<crate::ledger::LedgerRecord> {
        if self.fail {
            return Err(crate::ledger::Error::Backend("down".to_owned()));
        }
        self.records
            .lock()
            .expect("recording ledger lock")
            .push(record);
        Ok(crate::ledger::LedgerRecord {
            id: uuid::Uuid::nil(),
            action: String::new(),
            subject: None,
            object: None,
            scope: None,
            data: Value::Null,
            context: Value::Null,
            idempotency_key: None,
            at: chrono::Utc::now(),
            created_at: chrono::Utc::now(),
        })
    }

    async fn list(
        &self,
        _filter: &crate::ledger::LedgerFilter,
        _limit: i64,
        _offset: i64,
    ) -> Result<Vec<crate::ledger::LedgerRecord>> {
        Ok(Vec::new())
    }

    async fn count(&self, _filter: &crate::ledger::LedgerFilter) -> Result<i64> {
        Ok(0)
    }

    async fn get(&self, _id: uuid::Uuid) -> Result<Option<crate::ledger::LedgerRecord>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::{Activity, RecordingLedger};
    use crate::ledger::Entity;
    use serde_json::json;
    use std::sync::Arc;

    fn subject() -> Entity {
        Entity {
            kind: "cli".to_owned(),
            id: "resources create".to_owned(),
            label: None,
        }
    }

    #[tokio::test]
    async fn record_appends_action_subject_object_and_source() {
        let ledger = Arc::new(RecordingLedger::new());
        let shared = Arc::clone(&ledger);
        let activity = Activity::new(shared, subject(), "cli");
        let object = Entity {
            kind: "resource".to_owned(),
            id: "1".to_owned(),
            label: Some("posts".to_owned()),
        };
        activity
            .record(
                "resource.created",
                object,
                json!({ "after": { "name": "posts" } }),
            )
            .await;

        let rows = ledger.records.lock().expect("lock");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "resource.created");
        assert_eq!(
            rows[0].subject.as_ref().map(|s| s.kind.as_str()),
            Some("cli")
        );
        assert_eq!(
            rows[0].subject.as_ref().map(|s| s.id.as_str()),
            Some("resources create")
        );
        assert_eq!(rows[0].object.as_ref().map(|o| o.id.as_str()), Some("1"));
        assert_eq!(
            rows[0]
                .context
                .as_ref()
                .and_then(|c| c.get("source"))
                .and_then(|v| v.as_str()),
            Some("cli")
        );
    }

    #[tokio::test]
    async fn record_with_merges_extra_context_over_source() {
        let ledger = Arc::new(RecordingLedger::new());
        let shared = Arc::clone(&ledger);
        let activity = Activity::new(shared, subject(), "csv.import");
        activity
            .record_with(
                "posts.created",
                Entity {
                    kind: "posts".to_owned(),
                    id: "row".to_owned(),
                    label: None,
                },
                json!({ "after": {} }),
                json!({ "importId": "abc", "source": "csv.import" }),
            )
            .await;
        let context = ledger.records.lock().expect("lock")[0]
            .context
            .clone()
            .expect("context");
        assert_eq!(context["source"], "csv.import");
        assert_eq!(context["importId"], "abc");
    }

    #[tokio::test]
    async fn a_failed_append_is_swallowed() {
        let ledger = Arc::new(RecordingLedger::failing());
        let shared = Arc::clone(&ledger);
        let activity = Activity::new(shared, subject(), "http");
        activity
            .record(
                "resource.created",
                Entity {
                    kind: "resource".to_owned(),
                    id: "1".to_owned(),
                    label: None,
                },
                json!({}),
            )
            .await;
        assert!(ledger.records.lock().expect("lock").is_empty());
    }
}
