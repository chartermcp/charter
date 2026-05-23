//! Axum middleware that auto-instruments every HTTP request.
//!
//! Apply with `app.layer(otel.http_layer())`. The layer:
//!
//! - opens a span named after the matched route (or the raw URI path when
//!   the request didn't reach a route),
//! - records OpenTelemetry HTTP semantic-convention attributes
//!   (`http.request.method`, `http.route`, `http.response.status_code`),
//! - increments the `http.server.request.count` counter,
//! - records the `http.server.request.duration` histogram (milliseconds).

use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::Otel;

const ATTR_METHOD: &str = "http.request.method";
const ATTR_ROUTE: &str = "http.route";
const ATTR_STATUS: &str = "http.response.status_code";
const METRIC_REQUESTS: &str = "http.server.request.count";
const METRIC_DURATION: &str = "http.server.request.duration";

pub(crate) async fn instrument(State(otel): State<Otel>, req: Request, next: Next) -> Response {
    let method = req.method().as_str().to_owned();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned())
        .unwrap_or_else(|| req.uri().path().to_owned());

    let span = tracing::info_span!(
        target: "otel",
        "http.server.request",
        otel.name = %route,
    );
    span.set_attribute(ATTR_METHOD, method.clone());
    span.set_attribute(ATTR_ROUTE, route.clone());

    let start = Instant::now();
    let response = next.run(req).instrument(span.clone()).await;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let status = response.status().as_u16() as i64;

    span.set_attribute(ATTR_STATUS, status);

    otel.counter(METRIC_REQUESTS)
        .attr(ATTR_METHOD, method.clone())
        .attr(ATTR_ROUTE, route.clone())
        .attr(ATTR_STATUS, status)
        .inc();

    otel.histogram(METRIC_DURATION)
        .attr(ATTR_METHOD, method)
        .attr(ATTR_ROUTE, route)
        .attr(ATTR_STATUS, status)
        .record(elapsed_ms);

    response
}
