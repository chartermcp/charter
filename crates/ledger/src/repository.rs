//! Ledger persistence: the record types and the append-only [`Ledger`] repo.
//!
//! Depends only on [`kernel`] for the pool and error types, so `db` can
//! re-export this crate without a dependency cycle.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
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
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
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

const COLUMNS: &str = "id, action, subject, object, scope, data, context, \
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
const FILTER_CLAUSE: &str = "WHERE ($1::text IS NULL OR action = $1)
       AND ($2::text IS NULL OR subject->>'type' = $2)
       AND ($3::text IS NULL OR subject->>'id' = $3)";

/// Append-only audit-record store backed by Postgres.
///
/// Cheap to clone (wraps a [`kernel::Pool`]). Optionally carries `enrich` data
/// merged under the `context` of every appended record (e.g. service name,
/// environment) — set it once with [`Ledger::with_enrich`].
#[derive(Debug, Clone)]
pub struct Ledger {
    pool: PgPool,
    enrich: Value,
}

impl Ledger {
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            enrich: Value::Null,
        }
    }

    /// Context merged into every appended record. The record's own `context`
    /// keys win over `enrich` keys. Pass a JSON object.
    #[must_use]
    pub fn with_enrich(mut self, enrich: Value) -> Self {
        self.enrich = enrich;
        self
    }

    /// Append one immutable record and return the persisted row.
    ///
    /// When `record.idempotency_key` is set and already present, no new row is
    /// written and the original record is returned, so retries are safe.
    pub async fn append(&self, record: AppendRecord) -> Result<LedgerRecord> {
        let subject = optional_entity(record.subject)?;
        let object = optional_entity(record.object)?;
        let data = record.data.unwrap_or_else(empty_object);
        let context = merge_context(&self.enrich, record.context);

        let sql = format!(
            "INSERT INTO ledger
                (action, subject, object, scope, data, context, idempotency_key, at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE($8, now()))
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING {COLUMNS}"
        );
        let inserted = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&record.action)
            .bind(&subject)
            .bind(&object)
            .bind(&record.scope)
            .bind(&data)
            .bind(&context)
            .bind(&record.idempotency_key)
            .bind(record.at)
            .fetch_optional(&self.pool)
            .await?;

        if let Some(row) = inserted {
            return Ok(row);
        }

        // `DO NOTHING` returns no row only when the idempotency key collided;
        // fetch the original so the append stays idempotent.
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE idempotency_key = $1");
        let existing = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&record.idempotency_key)
            .fetch_one(&self.pool)
            .await?;
        Ok(existing)
    }

    /// List records matching `filter`, newest first, paginated by `limit` /
    /// `offset`. The caller is responsible for clamping `limit`/`offset`.
    pub async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM ledger {FILTER_CLAUSE}
             ORDER BY at DESC, id DESC
             LIMIT $4 OFFSET $5"
        );
        let rows = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&filter.action)
            .bind(&filter.subject_type)
            .bind(&filter.subject_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    /// Count records matching `filter`, ignoring pagination — drives the
    /// `total` in the list response's pagination meta.
    pub async fn count(&self, filter: &LedgerFilter) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM ledger {FILTER_CLAUSE}");
        let (total,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
            .bind(&filter.action)
            .bind(&filter.subject_type)
            .bind(&filter.subject_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(total)
    }

    /// Fetch a single record by id.
    pub async fn get(&self, id: Uuid) -> Result<Option<LedgerRecord>> {
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE id = $1");
        let row = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }
}

fn optional_entity(entity: Option<Entity>) -> Result<Option<Value>> {
    entity
        .map(serde_json::to_value)
        .transpose()
        .map_err(Error::Serialize)
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

/// Merge `enrich` (the base) with a record's `context` (which wins on key
/// conflicts). Both are treated as JSON objects; a non-object `context` is
/// passed through only when there is no enrichment to merge into.
fn merge_context(enrich: &Value, context: Option<Value>) -> Value {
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
