//! Shared handler instrumentation for planes whose errors implement
//! `IntoResponse`. `database::v1 handlers` keeps its own `map_error` instead
//! (bespoke per-variant span tagging), so this wrapper isn't used there.

use std::future::Future;

/// Supplies the `charter.error.code` tag [`with_resource_span`] sets on an
/// `Err`. Must read off the same classification the error renders as its
/// JSON:API `code`, so the span tag never disagrees with the wire response.
pub(crate) trait HandlerErrorCode: std::fmt::Display {
    /// The stable, low-cardinality code — the same value, from the same
    /// [`kernel::validation::codes`] constant, as the response body's JSON:API `code`.
    fn error_code(&self) -> &'static str;
}

/// Open a `charter.handler.{action}` span over `resource`, run `fut` inside
/// it, and on `Err` tag `charter.error.code` plus
/// `exception.type`/`exception.message`.
///
/// The span opens before `fut` runs, so `action`/`resource` must be known up
/// front. A handler that only learns its action partway through should open
/// the span and branch inside instead (see `database::v1 handlers::import`).
pub(crate) async fn with_resource_span<T, E>(
    telemetry: &otel::Handle,
    action: &str,
    resource: &str,
    fut: impl Future<Output = Result<T, E>>,
) -> Result<T, E>
where
    E: HandlerErrorCode,
{
    let scope = telemetry.resource_span(action, resource);
    let out = scope.run(fut).await;
    if let Err(err) = &out {
        let code = err.error_code();
        scope.error_code(code);
        scope.error(code, &err.to_string());
    }
    out
}
