//! Ledger core: the record types, the shared SQL, and the backend-agnostic
//! [`Ledger`] port that the native [`crate::ledger::PostgresLedger`] (sqlx) backend
//! satisfies via the shared [`COLUMNS`]/[`FILTER_CLAUSE`] consts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::ledger::error::{Error, Result};

/// Who initiated an action ([`AppendRecord::subject`]) or what it was performed
/// on ([`AppendRecord::object`]). Serialized into a jsonb column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Who to stamp on ledger rows as the acting subject.
///
/// Named separately from the data-plane [`crate::v1::Actor`] so the two
/// identities stay distinct. An upstream auth layer stashes this in request
/// extensions so handlers can name a subject via
/// `Option<Extension<AuditSubject>>`.
#[derive(Debug, Clone)]
pub struct AuditSubject(pub Entity);

/// One immutable audit record to append. `action` is required; everything
/// else is optional. `idempotency_key` makes the append a safe retry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppendRecord {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Entity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<Entity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// A persisted ledger row, mirroring the `ledger` table columns 1:1.
/// `sqlx::FromRow` lets [`crate::ledger::PostgresLedger`] `query_as` directly into it.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct LedgerRecord {
    pub id: Uuid,
    pub action: String,
    pub subject: Option<Value>,
    pub object: Option<Value>,
    pub scope: Option<Value>,
    pub data: Value,
    pub context: Value,
    pub idempotency_key: Option<String>,
    pub at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// The ledger column list, in table order, keeping the `RETURNING`/`SELECT`
/// clauses in step.
pub(crate) const COLUMNS: &str = "id, action, subject, object, scope, data, context, \
     idempotency_key, at, created_at";

/// Read filter for [`Ledger::list`] / [`Ledger::count`]. A `None` field is
/// not constrained.
#[derive(Debug, Clone, Default)]
pub struct LedgerFilter {
    pub action: Option<String>,
    pub subject_type: Option<String>,
    pub subject_id: Option<String>,
}

/// Shared `WHERE` clause for list and count, so both honor identical filters.
/// Each predicate is a no-op when its bound parameter is NULL, keeping the
/// parameter positions fixed regardless of which filters are set.
pub(crate) const FILTER_CLAUSE: &str = "WHERE ($1::text IS NULL OR action = $1)
       AND ($2::text IS NULL OR subject->>'type' = $2)
       AND ($3::text IS NULL OR subject->>'id' = $3)";

/// SQLite variant of [`FILTER_CLAUSE`]: no `::text` casts (SQLite rejects them).
/// `->>'…'` works via JSON1.
pub(crate) const SQLITE_FILTER_CLAUSE: &str = "WHERE ($1 IS NULL OR action = $1)
       AND ($2 IS NULL OR subject->>'type' = $2)
       AND ($3 IS NULL OR subject->>'id' = $3)";

/// Append-only audit-record store, agnostic to the backing store. Writes are
/// idempotent on `idempotency_key`; records are never updated or deleted.
#[async_trait::async_trait]
pub trait Ledger: Send + Sync {
    /// Append one immutable record and return the persisted row. If
    /// `record.idempotency_key` already exists, returns the original record
    /// instead of writing a new one.
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord>;

    /// List records matching `filter`, newest first, paginated by
    /// `limit`/`offset` (caller clamps these).
    async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>>;

    /// Count records matching `filter`, ignoring pagination.
    async fn count(&self, filter: &LedgerFilter) -> Result<i64>;

    /// Fetch a single record by id.
    async fn get(&self, id: Uuid) -> Result<Option<LedgerRecord>>;
}

/// Serialize an optional [`Entity`] into its jsonb [`Value`] for binding.
pub(crate) fn optional_entity(entity: Option<Entity>) -> Result<Option<Value>> {
    entity
        .map(serde_json::to_value)
        .transpose()
        .map_err(Error::Serialize)
}

pub(crate) fn empty_object() -> Value {
    Value::Object(Map::new())
}

/// Merge `enrich` (the base) with a record's `context` (which wins on key
/// conflicts). A non-object `context` passes through only when `enrich` has
/// nothing to merge into.
pub(crate) fn merge_context(enrich: &Value, context: Option<Value>) -> Value {
    let mut map = match enrich {
        Value::Object(m) => m.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            Map::new()
        }
    };
    match context {
        Some(Value::Object(m)) => {
            map.extend(m);
        }
        Some(other) if map.is_empty() => return other,
        _ => {}
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::{Entity, merge_context};
    use serde_json::json;

    #[test]
    fn entity_serializes_type_key_and_omits_absent_label() {
        let e = Entity {
            kind: "user".to_owned(),
            id: "1".to_owned(),
            label: None,
        };
        assert_eq!(
            serde_json::to_value(e).unwrap(),
            json!({ "type": "user", "id": "1" })
        );
    }

    #[test]
    fn entity_serializes_label_when_present() {
        let e = Entity {
            kind: "user".to_owned(),
            id: "1".to_owned(),
            label: Some("shreya".to_owned()),
        };
        assert_eq!(
            serde_json::to_value(e).unwrap(),
            json!({ "type": "user", "id": "1", "label": "shreya" })
        );
    }

    #[test]
    fn context_keys_win_over_enrich() {
        let enrich = json!({ "service": "billing", "env": "prod" });
        let merged = merge_context(&enrich, Some(json!({ "env": "staging", "trace_id": "t1" })));
        assert_eq!(
            merged,
            json!({ "service": "billing", "env": "staging", "trace_id": "t1" })
        );
    }

    #[test]
    fn empty_inputs_merge_to_empty_object() {
        assert_eq!(merge_context(&serde_json::Value::Null, None), json!({}));
    }

    #[test]
    fn enrich_only_is_preserved() {
        let enrich = json!({ "service": "billing" });
        assert_eq!(
            merge_context(&enrich, None),
            json!({ "service": "billing" })
        );
    }
}
