# otel

Thin, fluent wrapper around the official [OpenTelemetry Rust SDK](https://github.com/open-telemetry/opentelemetry-rust) for the charter workspace. One handle, three signals (metrics, traces, logs), and an axum middleware that auto-instruments every HTTP request.

## Why this crate

The official SDK is powerful but verbose: you wire up a `TracerProvider`, a `MeterProvider`, a `LoggerProvider`, an OTLP exporter for each, a `tracing-opentelemetry` bridge, sampling, batching, shutdown… for every binary.

`otel` does that once behind a single fluent builder, and gives callers a clone-able handle that exposes one-liner helpers:

```rust
otel.counter("orders.created").attr("region", region).inc();
otel.histogram("repo.load.duration_ms").record(elapsed_ms);
let _span = otel.span("repo.load").attr("resource.id", id).enter();
```

## Quickstart

```rust
use std::env;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let otel = otel::Otel::builder()
        .service_name("charter")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint_from_env()        // OTEL_EXPORTER_OTLP_ENDPOINT
        .install_tracing_subscriber()    // bridges `tracing` → OTel
        .build()?;

    // ... do work, emit metrics, build a Router, etc.

    otel.shutdown();                     // flush before exit
    Ok(())
}
```

The handle (`Otel`) is `Clone` — it wraps an `Arc` internally — so pass it around freely.

## Builder reference

| Method | Default | Purpose |
| --- | --- | --- |
| `service_name(name)` | `"unknown_service"` | Required `service.name` resource attribute. |
| `service_version(v)` | _unset_ | Adds `service.version` to the resource. |
| `otlp_endpoint(url)` | `http://localhost:4317` | Override the OTLP gRPC endpoint. |
| `otlp_endpoint_from_env()` | reads `OTEL_EXPORTER_OTLP_ENDPOINT` | Falls back to default if unset. |
| `sampling_ratio(f)` | `1.0` | `1.0` = always, `0.0` = never, parent-based otherwise. |
| `resource_attr(k, v)` | — | Append a custom `KeyValue` to the resource (e.g. `deployment.environment`). |
| `metric_export_interval(d)` | `10s` | Periodic reader interval for metrics. |
| `install_tracing_subscriber()` | off | Install a global `tracing` subscriber combining stdout `fmt`, OTel trace bridge, OTel metric bridge, and (if logs are enabled) OTel log bridge. |
| `env_filter(filter)` | reads `RUST_LOG`, else `info` | Override the subscriber filter directive. |
| `disable_metrics()` | metrics on | Skip the OTLP metric exporter. `otel.counter(...)` etc. become no-ops. |
| `disable_logs()` | logs on | Skip the OTLP log exporter and the `tracing` → OTel log bridge. Stdout `fmt` logging is unaffected. |
| `build()` | — | Finalize and return the `Otel` handle. |

## Metrics

```rust
otel.counter("http.server.request.count")
    .attr("http.route", route)
    .attr("http.response.status_code", status as i64)
    .inc();                              // or .add(n)

otel.histogram("http.server.request.duration")
    .attr("http.route", route)
    .record(elapsed_ms);

otel.gauge("worker.queue.depth").record(depth as f64);
```

Instruments are created lazily on first use and cached by name — emitting the same metric in a hot loop does not re-allocate.

Names should follow the [OpenTelemetry metric semantic conventions](https://opentelemetry.io/docs/specs/semconv/general/metrics/). Counters use `u64`, histograms and gauges use `f64`.

## Spans

```rust
let _span = otel
    .span("repo.load")
    .attr("resource.id", id)
    .attr("resource.kind", kind)
    .enter();

// ... work inside the span — closes on drop ...
```

`.start()` returns the span without entering it (useful when you want to instrument an async future via `.instrument(span)`). Attributes accept any `Into<opentelemetry::Value>` (string, bool, i64, f64).

## Axum HTTP middleware

```rust
let app = otel.instrument(
    Router::new()
        .merge(api::router())
        .nest("/v1/metadata", metadata::router(pool, setup)),
);
```

Per request the layer:

- opens a span named after the matched route (e.g. `/v1/metadata/resources/{id}`),
- annotates it with `http.request.method`, `http.route`, and `http.response.status_code`,
- increments `http.server.request.count`,
- records `http.server.request.duration` (milliseconds).

Routes that don't match anything use the raw URI path.

## Environment variables

| Variable | Used by |
| --- | --- |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `otlp_endpoint_from_env()` — defaults to `http://localhost:4317` |
| `OTEL_SERVICE_NAME` | Not auto-applied. Set via `service_name(env::var("OTEL_SERVICE_NAME")?)` if you want it. |
| `RUST_LOG` | Subscriber filter when `install_tracing_subscriber()` is called without `env_filter(...)` |

## Local stack

The repo's [compose.yaml](../../compose.yaml) ships a Jaeger 2.x container that embeds an OTLP collector. Bring it up alongside Postgres:

```sh
docker compose up -d
```

- **Jaeger UI** → http://localhost:16686 (traces)
- OTLP gRPC → `localhost:4317`
- OTLP HTTP → `localhost:4318`

**Jaeger v2's default OTLP config only accepts traces.** If you push metrics or logs to it the SDK logs `gRPC code: Unimplemented` for every batch. Either:

- call `.disable_metrics().disable_logs()` on the builder (what `charter serve` does), or
- swap Jaeger for a full OTel Collector with pipelines for all three signals and route traces from the collector into Jaeger.

## Shutdown

Always call `otel.shutdown()` before exiting:

```rust
tokio::select! {
    res = axum::serve(listener, app) => { otel.shutdown(); res? }
    _ = tokio::signal::ctrl_c() => {}
}
otel.shutdown();
```

Without it the last batch of spans, metrics, and logs may be dropped because the periodic exporter never gets a chance to flush.

## Direct SDK access

For advanced cases (custom samplers, manual instrument creation, accessing the global propagator) the underlying crates are re-exported under `otel::sdk`:

```rust
use otel::sdk::opentelemetry::KeyValue;
use otel::sdk::semconv::resource::SERVICE_NAMESPACE;

let attr = KeyValue::new(SERVICE_NAMESPACE, "charter");
```
