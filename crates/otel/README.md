# otel

Charter's telemetry port, plus a thin fluent wrapper around the official [OpenTelemetry Rust SDK](https://github.com/open-telemetry/opentelemetry-rust) that implements it. One handle, three signals (metrics, traces, logs), and an axum middleware that auto-instruments every HTTP request.

## The two layers

This crate has a deliberate split, and which one you use depends on where you sit:

| You are… | You use | Why |
| --- | --- | --- |
| The composition root (`crates/cli`) | `Otel::builder()` → `Otel` | Builds the SDK once per process and owns `shutdown()`. |
| Any other crate (`server`, `db`, `ledger`, `config`, `queue`) | the `Telemetry` trait, held as a `Handle` | Object-safe, expresses charter's domain vocabulary, and has a no-op plus a recording test double so nothing downstream depends on a live collector. |

**Downstream crates should not name `Otel` at all.** Store a `Handle` (`Arc<dyn Telemetry>`), default it to `noop()`, and let the composition root inject the real one. That is what makes every instrumented call site inert in tests and assertable with a `Recorder`.

## The `Telemetry` port

```rust
use otel::{DbOperation, DbQueryMetric, Handle};

struct Repo {
    pool: sqlx::PgPool,
    telemetry: Handle,
}

impl Repo {
    fn new(pool: sqlx::PgPool) -> Self {
        Self { pool, telemetry: otel::noop() }   // inert until wired
    }

    #[must_use]
    fn with_telemetry(self, telemetry: Handle) -> Self {
        Self { telemetry, ..self }
    }

    async fn load(&self, id: uuid::Uuid) -> sqlx::Result<Row> {
        let scope = self.telemetry.db_span(DbOperation::Select, Some("widgets"));
        let started = std::time::Instant::now();

        let out = scope
            .run(sqlx::query_as("SELECT * FROM widgets WHERE id = $1").bind(id).fetch_one(&self.pool))
            .await;

        match &out {
            Ok(_) => scope.db_rows(1),
            Err(err) => scope.error("backend", &err.to_string()),
        };
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: Some("widgets"),
            duration: started.elapsed(),
        });
        out
    }
}
```

`crates/db/src/postgres.rs` is the reference implementation of this pattern — copy it rather than reinventing.

### Trait surface

| Method | Purpose |
| --- | --- |
| `http_span(method, route)` | Root HTTP server span, named `{method} {route}`. |
| `resource_span(action, resource)` | Handler span, named `charter.handler.{action}`. |
| `db_span(op, table)` | Database span, named `db.{operation}`. |
| `current()` | A `Scope` over the *active* span, for enriching one opened elsewhere (middleware). |
| `record_http_request(&HttpRequestMetric)` | `charter.http.requests` + `charter.http.request.duration`. |
| `record_db_query(&DbQueryMetric)` | `charter.db.queries` + `charter.db.query.duration`. |
| `add_to_counter(name, n, attrs)` | Escape hatch for ad-hoc counters. |
| `record_histogram(name, v, attrs)` | Escape hatch for ad-hoc histograms. |
| `set_gauge(name, v, attrs)` | Escape hatch for ad-hoc gauges (last write wins). |
| `trace_context()` | W3C trace context of the active span, for cross-process hops. |
| `linked_span(name, cx)` | Continue a trace captured in another process (e.g. a queue job). |
| `capture_sql()` | Whether `db.query.text` may be recorded. Off by default. |
| `shutdown()` | Flush all three signals. The composition root calls this once. |

### `Scope`

Spans are handed out as a `Scope` wrapping a **non-entered** `tracing::Span`. Setters take `&self` and return `&Self`, so a handler opens the span once at the top and keeps tagging it as more becomes known:

```rust
let scope = telemetry.resource_span("show", "users");
scope.has_record_id(true);
match scope.run(service.show(id)).await {
    Ok(row) => { scope.record_found(true); /* ... */ }
    Err(err) => { scope.error_code("NOT_FOUND"); scope.error("NotFound", "record not found"); }
}
```

`Scope::run` (async) and `Scope::in_scope` (sync) are the only entry points — there is deliberately no public door to an `EnteredSpan`, which could be held across an `.await`.

Available setters: `route`, `method`, `status_code`, `resource`, `action`, `has_record_id`, `has_filters`, `user_role`, `auth_method`, `record_count`, `record_found`, `error_code`, `db_rows`, `db_statement`, `error`.

### Implementations

- **`Otel`** — the real SDK-backed handle (below).
- **`noop()`** — a process-wide shared inert `Handle`. Every method is a no-op, `trace_context()` is `None`, `capture_sql()` is `false`. This is the default for every struct that holds a `Handle`, so call sites never branch on `Option`.
- **`testing::Recorder`** — records every call into an in-memory buffer with a query API for assertions:

```rust
let recorder = otel::testing::Recorder::new();
let state = AppState::new(pool).with_telemetry(recorder.handle());

// ... drive a request ...

assert_eq!(recorder.counter_total("charter.http.requests"), 1);
assert_eq!(
    recorder.span_named("charter.handler.show").unwrap().attr("charter.resource"),
    Some("users"),
);
```

`Recorder` also exposes `events()`, `histogram_values(name)`, `gauge_value(name)`, `metric_attr(name, key)`, `spans()`, and `clear()`. Note that its `current()` approximates "the active span" as the most recently opened one — it cannot see real `tracing::Span::current()`. That holds for charter's call order (middleware enriches before handlers open inner spans); if you enrich an outer span after an inner one opened, assert against `spans()` rather than a single name.

## Emitted metrics

Built-in instruments (every request / query):

| Name | Kind | Attributes |
| --- | --- | --- |
| `charter.http.requests` | counter | `http.method`, `http.route`, `http.status_code` |
| `charter.http.request.duration` | histogram (ms) | same |
| `charter.db.queries` | counter | `db.operation`, `db.sql.table` (when known) |
| `charter.db.query.duration` | histogram (ms) | same |

CSV import jobs also emit ad-hoc instruments through the `Telemetry` escape hatches:

| Name | Kind | Attributes |
| --- | --- | --- |
| `csv.import.rows.success` | counter | `resource` |
| `csv.import.rows.failed` | counter | `resource`, `error_kind` |
| `csv.import.job.duration_ms` | histogram (ms) | `resource` |

Anything else is an ad-hoc metric emitted through `add_to_counter` / `record_histogram` / `set_gauge`.

On a Prometheus backend (including the Compose `lgtm` stack), these typically appear as `charter_http_requests_total`, `charter_http_request_duration_{bucket,sum,count}`, `charter_db_queries_total`, `charter_db_query_duration_{bucket,sum,count}`, and the matching `csv_import_*` series. Duration values are still milliseconds; the Prom name does not add a `_milliseconds_` suffix.

## Building the real handle

Only the composition root does this:

```rust
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let otel = otel::Otel::builder()
        .service_name("charter")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint_from_env()        // OTEL_EXPORTER_OTLP_ENDPOINT
        .install_tracing_subscriber()    // bridges `tracing` → OTel
        .build()?;

    let telemetry: otel::Handle = std::sync::Arc::new(otel.clone());
    // ... inject `telemetry` into AppState / repositories / the worker ...

    otel.shutdown();                     // flush before exit
    Ok(())
}
```

`Otel` is `Clone` — it wraps an `Arc` internally — so pass it around freely.

### Builder reference

| Method | Default | Purpose |
| --- | --- | --- |
| `service_name(name)` | `"unknown_service"` | Required `service.name` resource attribute. |
| `service_version(v)` | _unset_ | Adds `service.version` to the resource. |
| `otlp_endpoint(url)` | `http://localhost:4317` | Override the OTLP gRPC endpoint. |
| `otlp_endpoint_from_env()` | reads `OTEL_EXPORTER_OTLP_ENDPOINT` | Falls back to default if unset. |
| `sampling_ratio(f)` | `1.0` | `1.0` = always, `0.0` = never, parent-based otherwise. |
| `resource_attr(k, v)` | — | Append a custom `KeyValue` to the resource (e.g. `deployment.environment`). |
| `metric_export_interval(d)` | `10s` | Periodic reader interval for metrics. |
| `install_tracing_subscriber()` | off | Install a global `tracing` subscriber combining stderr `fmt`, OTel trace bridge, OTel metric bridge, and (if logs are enabled) OTel log bridge. |
| `env_filter(filter)` | reads `RUST_LOG`, else `info` | Override the subscriber filter directive. |
| `disable_metrics()` | metrics on | Skip the OTLP metric exporter. |
| `disable_logs()` | logs on | Skip the OTLP log exporter and the `tracing` → OTel log bridge. |
| `capture_sql(enabled)` | reads `CHARTER_OTEL_CAPTURE_SQL`, else off | Allow `db.query.text` on database spans. Off by default — query text can carry sensitive literals. |
| `build()` | — | Finalize and return the `Otel` handle. |

### Ad-hoc instruments on `Otel`

Beyond the trait, `Otel` keeps fluent inherent builders for advanced instrumentation. Instruments are created lazily on first use and cached by name, so emitting the same metric in a hot loop does not re-allocate.

```rust
otel.counter("orders.created").attr("region", region).inc();   // or .add(n)
otel.histogram("repo.load.duration_ms").record(elapsed_ms);
otel.gauge("worker.queue.depth").record(depth as f64);

let _span = otel.span("repo.load").attr("resource.id", id).enter();
```

Counters use `u64`; histograms and gauges use `f64`. Attributes accept any `Into<opentelemetry::Value>`. Names should follow the [OpenTelemetry metric semantic conventions](https://opentelemetry.io/docs/specs/semconv/general/metrics/).

## Axum HTTP middleware

`instrument` is a free function taking the router and a `Handle` — it works with `Otel`, `noop()`, or a `Recorder` alike:

```rust
let app = otel::instrument(router, state.telemetry());
```

Per request the layer:

- opens a span named `{method} {route}` from the matched-path template,
- tags it with `http.method`, `http.route`, `http.status_code`, and `exception.*` on 5xx,
- emits `charter.http.requests` and `charter.http.request.duration`.

Routes that don't match anything use the raw URI path. The layer also inserts a `RouteOverride` into request extensions, letting downstream middleware substitute a concrete resource into the route (`/v1/{resource}` → `/v1/users`) before the response returns. Note that the span *name* is fixed at creation — only the `http.route` attribute and the metric reflect the override.

Gated behind the default-on `axum` feature; depend on `otel` with `default-features = false` if you only need the port.

## Environment variables

| Variable | Used by |
| --- | --- |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `otlp_endpoint_from_env()` — defaults to `http://localhost:4317` |
| `OTEL_SERVICE_NAME` | Not auto-applied. Set via `service_name(env::var("OTEL_SERVICE_NAME")?)` if you want it. |
| `CHARTER_OTEL_CAPTURE_SQL` | Enables `db.query.text` on database spans unless `capture_sql(..)` overrides it. |
| `RUST_LOG` | Subscriber filter when `install_tracing_subscriber()` is called without `env_filter(...)` |

## Local stack

The repo's [compose.yaml](../../compose.yaml) ships Grafana's `otel-lgtm` image (OpenTelemetry Collector + Prometheus + Tempo + Loki + Grafana) alongside Postgres. Bring it up:

```sh
docker compose up -d
```

| Port | Use |
| --- | --- |
| `4317` | OTLP gRPC |
| `4318` | OTLP HTTP |
| `4000` | Grafana UI |
| `9090` | Prometheus API |
| `3200` | Tempo API |

Point Charter at the collector with `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317`. The LGTM stack accepts traces, metrics, and logs, so you do not need `.disable_metrics()` / `.disable_logs()` for local smoke tests.

Public setup guide: [OpenTelemetry](https://charterapp.dev/docs/opentelemetry/).

## Shutdown

Always call `shutdown()` before exiting — without it the last batch of spans, metrics, and logs may be dropped because the periodic exporter never gets a chance to flush. In charter this is `crates/cli`'s job: it runs once after any subcommand returns, with a bounded flush timeout.

## Direct SDK access

For advanced cases (custom samplers, manual instrument creation, accessing the global propagator) the underlying crates are re-exported under `otel::sdk`:

```rust
use otel::sdk::opentelemetry::KeyValue;
use otel::sdk::semconv::resource::SERVICE_NAMESPACE;

let attr = KeyValue::new(SERVICE_NAMESPACE, "charter");
```
