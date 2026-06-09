//! Cloudflare Workers [`Ledger`] backend.
//!
//! Speaks the Postgres wire protocol with `tokio-postgres` over a
//! `worker::Socket`, using `worker::postgres_tls::PassthroughTls` (Hyperdrive
//! terminates TLS, so the isolate passes bytes through). The connection string
//! comes from a Hyperdrive binding, which the `worker` crate resolves and hands
//! to [`CloudflareLedger::connect`]; this module stays free of the Worker `Env`.
//!
//! The SQL mirrors the native [`crate::PostgresLedger`] backend
//! statement-for-statement (same [`COLUMNS`]/[`FILTER_CLAUSE`], same idempotent
//! `ON CONFLICT DO NOTHING` append); only the driver differs.

use serde_json::Value;
use tokio_postgres::Client;
use tokio_postgres::config::Host;
use uuid::Uuid;
use worker::Socket;
use worker::postgres_tls::PassthroughTls;

use crate::error::{Error, Result};
use crate::repository::{
    AppendRecord, COLUMNS, FILTER_CLAUSE, Ledger, LedgerFilter, LedgerRecord, empty_object,
    merge_context, optional_entity,
};

/// tokio-postgres-backed [`Ledger`] for the Cloudflare Worker (wasm) runtime.
///
/// Workers are short-lived, so this holds a single connection rather than a
/// pool; construct one per request (or per isolate) via
/// [`CloudflareLedger::connect`]. Optionally carries `enrich` data merged under
/// the `context` of every appended record — set it with
/// [`CloudflareLedger::with_enrich`].
pub struct CloudflareLedger {
    client: Client,
    enrich: Value,
}

impl CloudflareLedger {
    /// Open a connection over `worker::Socket` from a Hyperdrive connection
    /// string. The driver future is detached onto the Worker's event loop with
    /// `spawn_local`; it resolves when the socket closes.
    pub async fn connect(conn_string: &str) -> Result<Self> {
        let config: tokio_postgres::Config = conn_string
            .parse()
            .map_err(|e: tokio_postgres::Error| Error::Backend(e.to_string()))?;

        let host = match config.get_hosts().first() {
            Some(Host::Tcp(host)) => host.clone(),
            _ => {
                return Err(Error::Backend(
                    "connection string must specify a TCP host".to_owned(),
                ));
            }
        };
        let port = config.get_ports().first().copied().unwrap_or(5432);

        let socket = Socket::builder()
            .connect(&host, port)
            .map_err(|e| Error::Backend(e.to_string()))?;
        let (client, connection) = config.connect_raw(socket, PassthroughTls).await?;
        wasm_bindgen_futures::spawn_local(async move {
            // Best-effort: drive the protocol until the socket closes; nothing to
            // do with the terminal result on a short-lived Worker connection.
            drop(connection.await);
        });

        Ok(Self {
            client,
            enrich: Value::Null,
        })
    }

    /// Context merged into every appended record. The record's own `context`
    /// keys win over `enrich` keys. Pass a JSON object.
    #[must_use]
    pub fn with_enrich(mut self, enrich: Value) -> Self {
        self.enrich = enrich;
        self
    }
}

#[async_trait::async_trait(?Send)]
impl Ledger for CloudflareLedger {
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord> {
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
        let inserted = self
            .client
            .query_opt(
                &sql,
                &[
                    &record.action,
                    &subject,
                    &object,
                    &record.scope,
                    &data,
                    &context,
                    &record.idempotency_key,
                    &record.at,
                ],
            )
            .await?;

        if let Some(row) = inserted {
            return Ok(LedgerRecord::from_row(&row));
        }

        // `DO NOTHING` returns no row only when the idempotency key collided;
        // fetch the original so the append stays idempotent.
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE idempotency_key = $1");
        let existing = self
            .client
            .query_one(&sql, &[&record.idempotency_key])
            .await?;
        Ok(LedgerRecord::from_row(&existing))
    }

    async fn list(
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
        let rows = self
            .client
            .query(
                &sql,
                &[
                    &filter.action,
                    &filter.subject_type,
                    &filter.subject_id,
                    &limit,
                    &offset,
                ],
            )
            .await?;
        Ok(rows.iter().map(LedgerRecord::from_row).collect())
    }

    async fn count(&self, filter: &LedgerFilter) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM ledger {FILTER_CLAUSE}");
        let row = self
            .client
            .query_one(
                &sql,
                &[&filter.action, &filter.subject_type, &filter.subject_id],
            )
            .await?;
        Ok(row.get::<_, i64>(0))
    }

    async fn get(&self, id: Uuid) -> Result<Option<LedgerRecord>> {
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE id = $1");
        let row = self.client.query_opt(&sql, &[&id]).await?;
        Ok(row.as_ref().map(LedgerRecord::from_row))
    }
}
