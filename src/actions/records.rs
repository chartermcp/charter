//! Reading and writing the records of resources, shared by the REST API, the MCP record tools,
//! the console and the assistant.
//!
//! Each action runs a request that [`Grant`](crate::support::api::authorized::Grant) already
//! authorized and returns JSON:API documents. Writes append their ledger entry in the same
//! transaction, attributed to the actor and source the caller set beforehand.

use laravel::db::{self, Row};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::support::api::authorized::{Authorized, Plan};
use crate::support::api::sql::{self, Sql};
use crate::support::api::{ApiError, document};
use crate::support::ledger::{self, RecordChange};

/// A page of records with its paging meta.
pub async fn list(access: &Authorized) -> laravel::Result<Value> {
    let (statement, query) = access.list()?;
    let rows = statement.query()?.select().await?;

    document::page(&access.resource, &rows, query, access.reveal)
}

/// One record, or `None` when no row matched the id and the caller's row filters.
pub async fn show(access: &Authorized) -> laravel::Result<Option<Value>> {
    let row = access.show()?.query()?.select_one().await?;

    document::found(&access.resource, row.as_ref(), access.reveal)
}

/// Create a record. The inner error is a conflict with a unique field.
pub async fn create(access: &Authorized) -> laravel::Result<Result<Value, ApiError>> {
    let (statement, attributes) = access.insert()?;

    db::transaction(async move |_| {
        let (row, saved) = save(access, statement, attributes).await?;

        if saved.is_ok() {
            let id = row.try_get::<Uuid>("id")?;
            ledger::record_change(RecordChange::Created, &access.resource, id, attributes).await?;
        }

        Ok(saved)
    })
    .await
}

/// Replace or patch a record. The inner error is a missing record or a conflict with a unique field.
pub async fn update(access: &Authorized) -> laravel::Result<Result<Value, ApiError>> {
    let (Plan::Replace { id, .. } | Plan::Update { id, .. }) = &access.plan else {
        return Err(laravel::Error::msg("the authorized plan does not match the handler"));
    };
    let id = *id;
    let (statement, attributes) = access.update()?;

    db::transaction(async move |_| {
        let locked = sql::lock(&access.resource, id, &access.row_filters(), &access.claims)
            .query()?
            .use_write_connection()
            .select_one()
            .await?;
        let Some(locked) = locked else {
            return Ok(Err(document::missing(&access.resource)));
        };

        let (row, saved) = save(access, statement, attributes).await?;

        if saved.is_ok() {
            let change = RecordChange::Updated {
                before: &stored(&locked, "attrs")?,
                after: &stored(&row, "stored")?,
            };
            ledger::record_change(change, &access.resource, id, attributes).await?;
        }

        Ok(saved)
    })
    .await
}

/// Soft-delete a record. Returns whether a row matched the id and the caller's row filters.
pub async fn delete(access: &Authorized) -> laravel::Result<bool> {
    let statement = access.delete()?;

    db::transaction(async move |_| {
        let Some(row) = statement.query()?.update_returning().await? else {
            return Ok(false);
        };

        let id = row.try_get::<Uuid>("id")?;
        // The ledger redacts every sensitive value, so ciphertext is passed on as stored...
        ledger::record_change(RecordChange::Deleted, &access.resource, id, &stored(&row, "attrs")?).await?;

        Ok(true)
    })
    .await
}

async fn save(
    access: &Authorized,
    statement: Sql,
    attributes: &Map<String, Value>,
) -> laravel::Result<(Row, Result<Value, ApiError>)> {
    let row = statement
        .query()?
        .use_write_connection()
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg("a write returned no outcome"))?;
    let saved = document::saved_record(&access.resource, attributes, Some(&row), access.reveal)?;

    Ok((row, saved))
}

fn stored(row: &Row, column: &str) -> laravel::Result<Map<String, Value>> {
    Ok(match row.try_get::<Value>(column)? {
        Value::Object(attributes) => attributes,
        _ => Map::new(),
    })
}
