//! Telemetry coverage for `kernel::registry_config::Store`. `config` talks to sqlx directly
//! rather than through `db`'s instrumented `Database` port, so without its own
//! `db.*` spans the registry import/export path would go untraced. Tests
//! inject a `Recorder` into `Store::with_telemetry` directly, using `TestApp` only for its Postgres pool.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::TestApp;
use otel::testing::Recorder;

/// Tables touched by both an import (write) and an export (read).
const IMPORTED_TABLES: [&str; 4] = ["resources", "fields", "permissions", "webhooks"];

fn minimal_config() -> kernel::registry_config::Config {
    kernel::registry_config::from_yaml(
        r"
resources:
  - name: widgets
    enabled: true
    fields:
      - field: title
fields:
  - name: title
    type: string
permissions:
  - resourceName: widgets
    role: user
    action: read
    fields: [title]
webhooks:
  - name: catch-all
    url: http://127.0.0.1:1/unused
    eventPattern: 'widgets.*'
    enabled: true
",
    )
    .expect("parse minimal registry yaml")
}

#[tokio::test]
async fn an_import_spans_every_registry_table_it_writes() {
    let app = TestApp::spawn().await;
    let recorder = Recorder::new();
    let store =
        kernel::registry_config::Store::new(app.pool.clone()).with_telemetry(recorder.handle());

    store
        .import(&minimal_config())
        .await
        .expect("import minimal registry");

    let spans = recorder.spans();
    for table in IMPORTED_TABLES {
        assert!(
            spans
                .iter()
                .any(|s| s.name() == "db.insert" && s.attr("db.sql.table") == Some(table)),
            "no db.insert span for `{table}`; recorded: {:?}",
            spans
                .iter()
                .map(|s| (s.name(), s.attr("db.sql.table")))
                .collect::<Vec<_>>()
        );
    }

    // The upserts also feed the shared `charter.db.*` pair, indistinguishable
    // from a `kernel::db::Postgres` write by shape.
    assert!(recorder.counter_total("charter.db.queries") >= 4);
    assert_eq!(
        recorder.histogram_values("charter.db.query.duration").len() as u64,
        recorder.counter_total("charter.db.queries"),
        "every counted query also records a duration"
    );
}

#[tokio::test]
async fn an_export_spans_every_registry_table_it_reads() {
    let app = TestApp::spawn().await;
    let recorder = Recorder::new();
    let store =
        kernel::registry_config::Store::new(app.pool.clone()).with_telemetry(recorder.handle());

    store.export().await.expect("export registry");

    let spans = recorder.spans();
    for table in IMPORTED_TABLES {
        let span = spans
            .iter()
            .find(|s| s.name() == "db.select" && s.attr("db.sql.table") == Some(table))
            .unwrap_or_else(|| panic!("no db.select span for `{table}`"));
        assert_eq!(span.attr("db.system"), Some("postgresql"));
        assert_eq!(span.attr("db.operation"), Some("select"));
    }
}

/// A `Store` without `with_telemetry` must stay silent — that default is
/// what lets every call site skip an `Option` check.
#[tokio::test]
async fn a_store_without_a_handle_records_nothing() {
    let app = TestApp::spawn().await;
    let recorder = Recorder::new();

    kernel::registry_config::Store::new(app.pool.clone())
        .export()
        .await
        .expect("export registry");

    assert!(recorder.events().is_empty());
}
