//! Cloudflare Workers [`Database`] backend.
//!
//! Speaks the Postgres wire protocol with `tokio-postgres` over a
//! `worker::Socket`, using `worker::postgres_tls::PassthroughTls` (Hyperdrive
//! terminates TLS, so the isolate passes bytes through). The connection string
//! comes from a Hyperdrive binding, which the `worker` crate resolves and hands
//! to [`Cloudflare::connect`]; this module stays free of the Worker `Env`.
//!
//! The SQL mirrors the native [`crate::Postgres`] backend statement-for-statement
//! (same `safe_table_name` quoting, same soft-delete filtering); `list`/`count`
//! are built by the shared [`crate::plan`] planner.

use serde_json::Value;
use tokio_postgres::Client;
use tokio_postgres::config::Host;
use uuid::Uuid;
use worker::Socket;
use worker::postgres_tls::PassthroughTls;

use shared::query::DbListQuery;

use crate::plan::{plan_count, plan_list};
use crate::{Database, DatabaseError, DatabaseResult, Record, safe_table_name};

/// tokio-postgres-backed [`Database`] for the Cloudflare Worker (wasm) runtime.
///
/// Workers are short-lived, so this holds a single connection rather than a pool;
/// construct one per request (or per isolate) via [`Cloudflare::connect`].
pub struct Cloudflare {
    client: Client,
}

impl Cloudflare {
    /// Open a connection over `worker::Socket` from a Hyperdrive connection
    /// string. The driver future is detached onto the Worker's event loop with
    /// `spawn_local`; it resolves when the socket closes.
    pub async fn connect(conn_string: &str) -> DatabaseResult<Self> {
        let config: tokio_postgres::Config = conn_string
            .parse()
            .map_err(|e: tokio_postgres::Error| DatabaseError::Backend(e.to_string()))?;

        let host = match config.get_hosts().first() {
            Some(Host::Tcp(host)) => host.clone(),
            _ => {
                return Err(DatabaseError::Backend(
                    "connection string must specify a TCP host".to_owned(),
                ));
            }
        };
        let port = config.get_ports().first().copied().unwrap_or(5432);

        let socket = Socket::builder()
            .connect(&host, port)
            .map_err(|e| DatabaseError::Backend(e.to_string()))?;
        let (client, connection) = config.connect_raw(socket, PassthroughTls).await?;
        wasm_bindgen_futures::spawn_local(async move {
            // Best-effort: drive the protocol until the socket closes; nothing to
            // do with the terminal result on a short-lived Worker connection.
            drop(connection.await);
        });

        Ok(Self { client })
    }
}

#[async_trait::async_trait(?Send)]
impl Database for Cloudflare {
    async fn ping(&self) -> DatabaseResult<()> {
        self.client.execute("SELECT 1", &[]).await?;
        Ok(())
    }

    async fn insert(&self, table: &str, data: &Value) -> DatabaseResult<Record> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"INSERT INTO "{t}" (data) VALUES ($1)
               RETURNING id, created_at, updated_at, deleted_at, data"#
        );
        let row = self.client.query_one(&sql, &[data]).await?;
        Ok(Record::from_row(&row))
    }

    async fn get(&self, table: &str, id: Uuid) -> DatabaseResult<Option<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE id = $1 AND deleted_at IS NULL"#
        );
        let row = self.client.query_opt(&sql, &[&id]).await?;
        Ok(row.as_ref().map(Record::from_row))
    }

    async fn list(&self, table: &str, query: &DbListQuery) -> DatabaseResult<Vec<Record>> {
        let planned = plan_list(table, query)?;
        let rows = self
            .client
            .query(&planned.sql, &planned.param_refs())
            .await?;
        Ok(rows.iter().map(Record::from_row).collect())
    }

    async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> DatabaseResult<Vec<Record>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE id = ANY($1) AND deleted_at IS NULL"#
        );
        let rows = self.client.query(&sql, &[&ids]).await?;
        Ok(rows.iter().map(Record::from_row).collect())
    }

    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> DatabaseResult<i64> {
        if let Some(opts) = filter {
            let planned = plan_count(table, opts)?;
            let row = self
                .client
                .query_one(&planned.sql, &planned.param_refs())
                .await?;
            return Ok(row.get::<_, i64>(0));
        }
        let t = safe_table_name(table);
        let sql = format!(r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#);
        let row = self.client.query_one(&sql, &[]).await?;
        Ok(row.get::<_, i64>(0))
    }

    async fn update(&self, table: &str, id: Uuid, data: &Value) -> DatabaseResult<Option<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET data = $2, updated_at = now()
               WHERE id = $1 AND deleted_at IS NULL
               RETURNING id, created_at, updated_at, deleted_at, data"#
        );
        let row = self.client.query_opt(&sql, &[&id, data]).await?;
        Ok(row.as_ref().map(Record::from_row))
    }

    async fn delete(&self, table: &str, id: Uuid) -> DatabaseResult<bool> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET deleted_at = now()
               WHERE id = $1 AND deleted_at IS NULL"#
        );
        let affected = self.client.execute(&sql, &[&id]).await?;
        Ok(affected > 0)
    }
}
