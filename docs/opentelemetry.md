When `OTEL_EXPORTER_OTLP_ENDPOINT` is unset, logs go to stderr and traces stay local.

## Enable export

Set `OTEL_EXPORTER_OTLP_ENDPOINT` to send traces.

```sh
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318
OTEL_RESOURCE_ATTRIBUTES=deployment.environment.name=local
```

Charter uses OTLP HTTP on port 4318. The service name is always `charter`. `OTEL_SERVICE_NAME` is ignored. A malformed endpoint turns export off instead of stopping the process.

## Collector

Optional Sentry OTLP: set `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` and `OTEL_EXPORTER_OTLP_TRACES_HEADERS`.

## Assistant

Charter exports Assistant runs and tool calls as `assistant.run` and `assistant.tool` spans. See [Assistant telemetry](/docs/assistant#telemetry) for their attributes.

## Logs

`LOG_LEVEL` sets log detail. The default is `info`.

## Next steps

- [Environment variables](/docs/environment-variables)
- [Deploy with Docker](/docs/docker)
