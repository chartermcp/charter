//! End-to-end tests for the append-only `ledger` store against a real
//! testcontainers Postgres: a record round-trips through jsonb columns, the
//! `enrich` context is merged, and an idempotency key makes `append` a safe
//! retry (no duplicate row).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::time::Duration;

use db::Pool;
use ledger::{AppendRecord, Entity, Ledger, PostgresLedger};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres");
    let host = container.get_host().await.expect("container host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect pg");
    db::ensure_schema(&pool, &[ledger::STATEMENTS])
        .await
        .expect("ensure schema");
    DbHarness {
        pool,
        _container: container,
    }
}

#[tokio::test]
async fn append_round_trips_and_merges_enrich() {
    let harness = fresh_db().await;
    let ledger = PostgresLedger::new(harness.pool.clone())
        .with_enrich(json!({ "service": "billing-api", "env": "prod" }));

    let record = ledger
        .append(AppendRecord {
            action: "subscription.created".to_owned(),
            subject: Some(Entity {
                kind: "user".to_owned(),
                id: "1".to_owned(),
                label: Some("shreya".to_owned()),
            }),
            object: Some(Entity {
                kind: "subscription".to_owned(),
                id: "sub_123".to_owned(),
                label: None,
            }),
            scope: Some(json!({ "org": "acme", "project": "billing" })),
            data: Some(json!({ "plan": "pro", "interval": "month" })),
            // The record's own context key wins over the enrich default.
            context: Some(json!({ "env": "staging", "request_id": "req_abc" })),
            ..Default::default()
        })
        .await
        .expect("append record");

    assert_eq!(record.action, "subscription.created");
    assert_eq!(
        record.subject,
        Some(json!({ "type": "user", "id": "1", "label": "shreya" }))
    );
    assert_eq!(
        record.object,
        Some(json!({ "type": "subscription", "id": "sub_123" }))
    );
    assert_eq!(record.data, json!({ "plan": "pro", "interval": "month" }));
    // enrich + record context merged, with the record's `env` overriding.
    assert_eq!(
        record.context,
        json!({ "service": "billing-api", "env": "staging", "request_id": "req_abc" })
    );
}

#[tokio::test]
async fn idempotency_key_dedupes() {
    let harness = fresh_db().await;
    let ledger = PostgresLedger::new(harness.pool.clone());

    let make = || AppendRecord {
        action: "order.paid".to_owned(),
        idempotency_key: Some("evt_123".to_owned()),
        data: Some(json!({ "amount": 100 })),
        ..Default::default()
    };

    let first = ledger.append(make()).await.expect("first append");
    let second = ledger.append(make()).await.expect("second append");

    assert_eq!(
        first.id, second.id,
        "repeat append returns the original row"
    );

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger WHERE idempotency_key = $1")
        .bind("evt_123")
        .fetch_one(&harness.pool)
        .await
        .expect("count rows");
    assert_eq!(count, 1, "no duplicate row written");
}
