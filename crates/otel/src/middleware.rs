//! Axum middleware that auto-instruments every HTTP request through a
//! [`crate::Handle`].
//!
//! Apply with [`crate::instrument`]. The layer:
//!
//! - opens an HTTP span via [`crate::Telemetry::http_span`], named from the
//!   matched-route template (or the raw URI path when the request didn't
//!   reach a route),
//! - lets downstream middleware substitute a resource-specific route via
//!   [`RouteOverride`] before the response is finalized,
//! - tags the span with `http.route` and `http.status_code`, and marks it
//!   as an error for 5xx responses,
//! - emits one [`crate::Telemetry::record_http_request`] call.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;

use crate::Handle;
use crate::telemetry::HttpRequestMetric;

const DEFAULT_SERVER_ERROR_REASON: &str = "server error";

/// A slot downstream middleware fills with the resource-substituted route
/// (e.g. `/v1/users/{id}`) once it is known.
///
/// This middleware inserts an empty `RouteOverride` into the request
/// extensions before calling into the rest of the stack; charter's
/// resource-context middleware fills it once the concrete resource name is
/// resolved.
///
/// Note: the HTTP span's *name* is fixed at creation from the matched-path
/// template, since a `tracing` span's name can't change after the span is
/// built. The override only affects the `http.route` attribute and the
/// `record_http_request` metric — which is what dashboards actually query
/// — so both still see the substituted, bounded-cardinality route.
#[derive(Clone, Debug, Default)]
pub struct RouteOverride(pub Arc<OnceLock<String>>);

pub(crate) async fn instrument(
    State(telemetry): State<Handle>,
    mut req: Request,
    next: Next,
) -> Response {
    let method = req.method().as_str().to_owned();
    let fallback_route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| req.uri().path().to_owned(), |m| m.as_str().to_owned());

    let route_override = RouteOverride::default();
    req.extensions_mut().insert(route_override.clone());

    let scope = telemetry.http_span(&method, &fallback_route);

    let start = Instant::now();
    let response = scope.run(next.run(req)).await;
    let elapsed = start.elapsed();

    let effective_route = route_override.0.get().cloned().unwrap_or(fallback_route);
    let status = response.status().as_u16();

    scope.route(&effective_route);
    scope.status_code(status);
    if status >= 500 {
        let reason = response
            .status()
            .canonical_reason()
            .unwrap_or(DEFAULT_SERVER_ERROR_REASON);
        scope.error("http.server_error", reason);
    }

    telemetry.record_http_request(&HttpRequestMetric {
        method: &method,
        route: &effective_route,
        status,
        duration: elapsed,
    });

    response
}
