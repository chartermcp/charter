//! End-to-end tests for the append-only `ledger` store: a record round-trips
//! through jsonb columns, `enrich` context is merged, and an idempotency key
//! makes `append` a safe retry (no duplicate row).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{raw_postgres, step};
use kernel::db::Pool;
use kernel::ledger::{AppendRecord, Entity, Ledger, PostgresLedger};
use serde_json::json;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres().await;
    DbHarness {
        pool,
        _container: container,
    }
}

async fn step_append_round_trips_and_merges_enrich(db: &DbHarness) {
    step("append_round_trips_and_merges_enrich");
    let ledger = PostgresLedger::new(db.pool.as_postgres().expect("pg").clone())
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

async fn step_idempotency_key_dedupes(db: &DbHarness) {
    step("idempotency_key_dedupes");
    let ledger = PostgresLedger::new(db.pool.as_postgres().expect("pg").clone());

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

    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM metadata_ledger WHERE idempotency_key = $1")
            .bind("evt_123")
            .fetch_one(db.pool.as_postgres().expect("pg"))
            .await
            .expect("count rows");
    assert_eq!(count, 1, "no duplicate row written");
}

#[tokio::test]
async fn append_and_idempotency() {
    let db = fresh_db().await;

    step_append_round_trips_and_merges_enrich(&db).await;
    step_idempotency_key_dedupes(&db).await;
}
