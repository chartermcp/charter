//! Ledger core: the wasm-safe record types, the shared SQL, and the
//! backend-agnostic [`Ledger`] port.
//!
//! This module compiles for `wasm32-unknown-unknown` with no sqlx — it only
//! uses `serde`/`serde_json`/`chrono`/`uuid` — so both the native
//! [`crate::PostgresLedger`] (sqlx) and the [`crate::CloudflareLedger`]
//! (`tokio-postgres` over
//! `worker::Socket`, under the `cloudflare` feature) backends can satisfy the
//! same contract. The two backends run identical SQL via the shared
//! [`COLUMNS`]/[`FILTER_CLAUSE`] consts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::error::{Error, Result};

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

/// The resolved acting principal for a request, carrying the subject [`Entity`]
/// to stamp on audit records.
///
/// An upstream auth layer (which knows about the `auth` crate) resolves the
/// caller and stashes this in the request extensions, so audit-writing handlers
/// in crates that must not depend on `auth` (e.g. `fields`, which `db` depends
/// on) can name a subject by extracting `Option<Extension<Actor>>`.
#[derive(Debug, Clone)]
pub struct Actor(pub Entity);

/// One immutable audit record to append.
///
/// `action` is required; everything else is optional. `at` defaults to the
/// write time, and `idempotency_key` makes the append a safe retry (a repeat
/// returns the original record).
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
///
/// The `sqlx::FromRow` derive lets the native [`crate::PostgresLedger`] backend
/// `query_as` directly into it; the `cloudflare` backend builds it from a
/// `tokio_postgres::Row` via [`LedgerRecord::from_row`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::FromRow))]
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

#[cfg(feature = "cloudflare")]
impl LedgerRecord {
    /// Map a `tokio_postgres::Row` carrying the ten ledger columns into a
    /// `LedgerRecord`. The Cloudflare backend always selects them by name (see
    /// [`COLUMNS`]), so column-name lookups are stable. (The sqlx backend uses
    /// the `FromRow` derive above instead.)
    pub(crate) fn from_row(row: &tokio_postgres::Row) -> Self {
        Self {
            id: row.get("id"),
            action: row.get("action"),
            subject: row.get("subject"),
            object: row.get("object"),
            scope: row.get("scope"),
            data: row.get("data"),
            context: row.get("context"),
            idempotency_key: row.get("idempotency_key"),
            at: row.get("at"),
            created_at: row.get("created_at"),
        }
    }
}

/// The ledger column list, in table order. Shared by both backends so their
/// `RETURNING`/`SELECT` clauses (and [`LedgerRecord::from_row`]) stay in step.
pub(crate) const COLUMNS: &str = "id, action, subject, object, scope, data, context, \
     idempotency_key, at, created_at";

/// Read filter for [`Ledger::list`] / [`Ledger::count`]. A `None` field is not
/// constrained. `subject_type`/`subject_id` match the jsonb `subject->>'type'`
/// and `subject->>'id'` of each record.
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

/// Backend-appropriate marker for the [`Ledger`] supertrait bound.
///
/// The native (sqlx) build runs on a multi-threaded tokio runtime and hands an
/// `Arc<dyn Ledger>` to axum, which requires `Send + Sync`. The Cloudflare
/// (wasm) build is single-threaded and the tokio-postgres client rides a `!Send`
/// `worker::Socket`, so the bound is dropped there.
#[cfg(not(feature = "cloudflare"))]
pub trait MaybeSendSync: Send + Sync {}
#[cfg(not(feature = "cloudflare"))]
impl<T: Send + Sync + ?Sized> MaybeSendSync for T {}

#[cfg(feature = "cloudflare")]
pub trait MaybeSendSync {}
#[cfg(feature = "cloudflare")]
impl<T: ?Sized> MaybeSendSync for T {}

/// Append-only audit-record store, agnostic to the backing store.
///
/// Writes go through [`Ledger::append`], which stores an immutable
/// [`AppendRecord`] and is idempotent on `idempotency_key`. Records are never
/// updated or deleted; the read side is a paginated, filterable [`Ledger::list`]
/// plus a single-record [`Ledger::get`]. Construction (and the `enrich` context
/// merged into every record) is an inherent concern of each concrete backend.
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait Ledger: MaybeSendSync {
    /// Append one immutable record and return the persisted row.
    ///
    /// When `record.idempotency_key` is set and already present, no new row is
    /// written and the original record is returned, so retries are safe.
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord>;

    /// List records matching `filter`, newest first, paginated by `limit` /
    /// `offset`. The caller is responsible for clamping `limit`/`offset`.
    async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>>;

    /// Count records matching `filter`, ignoring pagination — drives the
    /// `total` in the list response's pagination meta.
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
/// conflicts). Both are treated as JSON objects; a non-object `context` is
/// passed through only when there is no enrichment to merge into.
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
