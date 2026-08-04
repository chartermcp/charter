//! Charter's telemetry vocabulary.
//!
//! [`Telemetry`] is the port every downstream crate is meant to depend on
//! instead of `Otel` directly: it is object-safe, expresses attributes in
//! domain terms (`resource`, `action`, `db operation`, ...), and has a
//! [`noop`] implementation plus a recording test double
//! ([`crate::testing::Recorder`]) so no call site outside `crates/otel` ever
//! touches `KeyValue`, semantic-convention strings, or
//! `tracing_opentelemetry::OpenTelemetrySpanExt`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use opentelemetry::propagation::{Extractor, Injector};
use opentelemetry::trace::Status;
use opentelemetry::{Value, global};
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

// --- attribute keys ---------------------------------------------------------
// Exact strings dashboards and downstream tests query. Keep in sync with the
// doc comments on `Telemetry` and `Scope`.

const ATTR_HTTP_METHOD: &str = "http.method";
const ATTR_HTTP_ROUTE: &str = "http.route";
const ATTR_HTTP_STATUS_CODE: &str = "http.status_code";
const ATTR_DB_SYSTEM: &str = "db.system";
const ATTR_DB_OPERATION: &str = "db.operation";
const ATTR_DB_SQL_TABLE: &str = "db.sql.table";
const ATTR_DB_RESPONSE_ROWS: &str = "db.response.rows";
const ATTR_DB_QUERY_TEXT: &str = "db.query.text";
const ATTR_CHARTER_RESOURCE: &str = "charter.resource";
const ATTR_CHARTER_ACTION: &str = "charter.action";
const ATTR_CHARTER_HAS_RECORD_ID: &str = "charter.has_record_id";
const ATTR_CHARTER_HAS_FILTERS: &str = "charter.permission.has_filters";
const ATTR_CHARTER_USER_ROLE: &str = "charter.user.role";
const ATTR_CHARTER_AUTH_METHOD: &str = "charter.auth.method";
const ATTR_CHARTER_RECORD_COUNT: &str = "charter.response.record_count";
const ATTR_CHARTER_RECORD_FOUND: &str = "charter.record.found";
const ATTR_CHARTER_ERROR_CODE: &str = "charter.error.code";
const ATTR_EXCEPTION_TYPE: &str = "exception.type";
const ATTR_EXCEPTION_MESSAGE: &str = "exception.message";
const DB_SYSTEM_POSTGRESQL: &str = "postgresql";

/// `charter.http.requests` counter name.
pub(crate) const METRIC_HTTP_REQUESTS: &str = "charter.http.requests";
/// `charter.http.request.duration` histogram name.
pub(crate) const METRIC_HTTP_REQUEST_DURATION: &str = "charter.http.request.duration";
/// `charter.db.queries` counter name.
pub(crate) const METRIC_DB_QUERIES: &str = "charter.db.queries";
/// `charter.db.query.duration` histogram name.
pub(crate) const METRIC_DB_QUERY_DURATION: &str = "charter.db.query.duration";

const TRACEPARENT_HEADER: &str = "traceparent";
const TRACESTATE_HEADER: &str = "tracestate";

/// Charter's telemetry port. One handle, cloned everywhere; [`Noop`] when
/// telemetry is off so call sites never branch on `Option`.
///
/// Implementations must be object-safe (`Send + Sync + Debug + 'static`) so
/// a [`Handle`] can live in `AppState`, `JobContext`, or a `Postgres` port
/// without generic parameters leaking through the whole workspace.
pub trait Telemetry: Send + Sync + std::fmt::Debug + 'static {
    /// Open the root HTTP server span, named `{method} {route}`. The
    /// returned [`Scope`] is not entered — run request handling inside it
    /// via [`Scope::run`].
    fn http_span(&self, method: &str, route: &str) -> Scope;

    /// Open a resource-handler span, named `charter.handler.{action}`, and
    /// pre-tag it with `charter.resource` and `charter.action`.
    fn resource_span(&self, action: &str, resource: &str) -> Scope;

    /// Open a database span, named `db.{operation}`, pre-tagged with
    /// `db.system = "postgresql"`, `db.operation`, and (when known)
    /// `db.sql.table`.
    fn db_span(&self, op: DbOperation, table: Option<&str>) -> Scope;

    /// A [`Scope`] over the currently active span, for enriching a span
    /// opened elsewhere (e.g. middleware that did not open the span
    /// itself).
    fn current(&self) -> Scope;

    /// Record one HTTP request: increments the `charter.http.requests`
    /// counter and records the `charter.http.request.duration` histogram
    /// (milliseconds), both tagged with `http.method`, `http.status_code`,
    /// and `http.route`.
    fn record_http_request(&self, m: &HttpRequestMetric<'_>);

    /// Record one database query: increments the `charter.db.queries`
    /// counter and records the `charter.db.query.duration` histogram
    /// (milliseconds), tagged with `db.operation` and, when known,
    /// `db.sql.table`.
    fn record_db_query(&self, m: &DbQueryMetric<'_>);

    /// Escape hatch for ad-hoc counters that don't fit the fixed
    /// `charter.http.*` / `charter.db.*` vocabulary (e.g. CSV import row
    /// counts). Adds `n` to the named counter.
    fn add_to_counter(&self, name: &'static str, n: u64, attrs: &[(&'static str, &str)]);

    /// Escape hatch for ad-hoc histograms. Records `v` on the named
    /// histogram.
    fn record_histogram(&self, name: &'static str, v: f64, attrs: &[(&'static str, &str)]);

    /// The W3C trace context of the currently active span, or `None` when
    /// telemetry is disabled, the span is unsampled, or the propagator
    /// injected nothing.
    fn trace_context(&self) -> Option<TraceContext>;

    /// Open a span named `name` that continues a trace captured in another
    /// process (e.g. a queue hop), so the two appear as one trace.
    ///
    /// This has to open a *new* span rather than re-parent the active one:
    /// the parent can only be set before a span is entered, and by the time
    /// a job handler runs, its span is already started. Run the continued
    /// work inside the returned [`Scope`] via [`Scope::run`].
    fn linked_span(&self, name: &str, cx: &TraceContext) -> Scope;

    /// Whether `db.query.text` may be recorded. Opt-in and off by default
    /// (`CHARTER_OTEL_CAPTURE_SQL`) since query text can carry sensitive
    /// literals.
    fn capture_sql(&self) -> bool;

    /// Flush spans, metrics, and logs. Call once before process exit.
    fn shutdown(&self);
}

/// The handle every consumer stores. Cheap to clone — implementations wrap
/// their state in an `Arc` internally.
pub type Handle = Arc<dyn Telemetry>;

/// A disabled handle. Every method is inert: spans are [`Scope::disabled`],
/// metrics go nowhere, [`Telemetry::trace_context`] returns `None`, and
/// [`Telemetry::capture_sql`] returns `false`.
#[must_use]
pub fn noop() -> Handle {
    static NOOP: OnceLock<Handle> = OnceLock::new();
    Arc::clone(NOOP.get_or_init(|| Arc::new(Noop)))
}

/// A [`Telemetry`] implementation whose every method is inert. Obtain a
/// shared handle via [`noop`] rather than constructing this directly.
#[derive(Debug, Clone, Copy, Default)]
pub struct Noop;

impl Telemetry for Noop {
    fn http_span(&self, _method: &str, _route: &str) -> Scope {
        Scope::disabled()
    }

    fn resource_span(&self, _action: &str, _resource: &str) -> Scope {
        Scope::disabled()
    }

    fn db_span(&self, _op: DbOperation, _table: Option<&str>) -> Scope {
        Scope::disabled()
    }

    fn current(&self) -> Scope {
        Scope::disabled()
    }

    fn record_http_request(&self, _m: &HttpRequestMetric<'_>) {}

    fn record_db_query(&self, _m: &DbQueryMetric<'_>) {}

    fn add_to_counter(&self, _name: &'static str, _n: u64, _attrs: &[(&'static str, &str)]) {}

    fn record_histogram(&self, _name: &'static str, _v: f64, _attrs: &[(&'static str, &str)]) {}

    fn trace_context(&self) -> Option<TraceContext> {
        None
    }

    fn linked_span(&self, _name: &str, _cx: &TraceContext) -> Scope {
        Scope::disabled()
    }

    fn capture_sql(&self) -> bool {
        false
    }

    fn shutdown(&self) {}
}

/// A sink that observes attributes set on a [`Scope`] after creation. Only
/// [`crate::testing::Recorder`] implements this; production `Scope`s carry
/// `None` and pay nothing beyond an `Option` check.
pub(crate) trait ScopeSink: std::fmt::Debug + Send + Sync {
    fn set(&self, key: &'static str, value: String);
}

/// An enrichment guard over a **non-entered** [`tracing::Span`].
///
/// Setters take `&self` and return `&Self`, so attributes discovered
/// mid-request (record count, error code, ...) land on a span opened
/// earlier. This is deliberate: it lets a handler open a span once at the
/// top and keep tagging it as more becomes known, without re-borrowing a
/// `&mut`.
///
/// `Scope` intentionally exposes no way to obtain an `EnteredSpan`. The only
/// entry points are [`Scope::run`] (async) and [`Scope::in_scope`] (sync) —
/// there is no public door to a guard that could be held across an
/// `.await`, which is exactly the footgun a manually-entered span invites.
#[derive(Clone, Debug)]
pub struct Scope {
    span: tracing::Span,
    sink: Option<Arc<dyn ScopeSink>>,
}

impl Scope {
    /// A scope over a disabled span; every setter is a no-op.
    #[must_use]
    pub const fn disabled() -> Self {
        Self::new(tracing::Span::none())
    }

    /// Wrap an already-built span with no recording sink (the production
    /// path).
    pub(crate) const fn new(span: tracing::Span) -> Self {
        Self { span, sink: None }
    }

    /// Wrap an already-built span with a recording sink (the
    /// [`crate::testing::Recorder`] path).
    pub(crate) fn with_sink(span: tracing::Span, sink: Arc<dyn ScopeSink>) -> Self {
        Self {
            span,
            sink: Some(sink),
        }
    }

    /// The wrapped `tracing` span, for callers that need to interoperate
    /// with plain `tracing` APIs.
    #[must_use]
    pub const fn span(&self) -> &tracing::Span {
        &self.span
    }

    /// Set one attribute on the underlying span, and mirror it into the
    /// recording sink (if any). Every typed setter below delegates here so
    /// there is exactly one place that talks to
    /// `OpenTelemetrySpanExt::set_attribute` and the sink.
    fn set(&self, key: &'static str, value: impl Into<Value>) -> &Self {
        let value = value.into();
        if let Some(sink) = &self.sink {
            sink.set(key, value.as_str().into_owned());
        }
        self.span.set_attribute(key, value);
        self
    }

    /// `http.route`.
    pub fn route(&self, v: &str) -> &Self {
        self.set(ATTR_HTTP_ROUTE, v.to_owned())
    }

    /// `http.method`.
    pub fn method(&self, v: &str) -> &Self {
        self.set(ATTR_HTTP_METHOD, v.to_owned())
    }

    /// `http.status_code`.
    pub fn status_code(&self, v: u16) -> &Self {
        self.set(ATTR_HTTP_STATUS_CODE, i64::from(v))
    }

    /// `charter.resource`.
    pub fn resource(&self, v: &str) -> &Self {
        self.set(ATTR_CHARTER_RESOURCE, v.to_owned())
    }

    /// `charter.action`.
    pub fn action(&self, v: &str) -> &Self {
        self.set(ATTR_CHARTER_ACTION, v.to_owned())
    }

    /// `charter.has_record_id`.
    pub fn has_record_id(&self, v: bool) -> &Self {
        self.set(ATTR_CHARTER_HAS_RECORD_ID, v)
    }

    /// `charter.permission.has_filters`.
    pub fn has_filters(&self, v: bool) -> &Self {
        self.set(ATTR_CHARTER_HAS_FILTERS, v)
    }

    /// `charter.user.role`.
    pub fn user_role(&self, v: &str) -> &Self {
        self.set(ATTR_CHARTER_USER_ROLE, v.to_owned())
    }

    /// `charter.auth.method`.
    pub fn auth_method(&self, v: AuthMethod) -> &Self {
        self.set(ATTR_CHARTER_AUTH_METHOD, v.as_str())
    }

    /// `charter.response.record_count`.
    pub fn record_count(&self, n: usize) -> &Self {
        self.set(ATTR_CHARTER_RECORD_COUNT, clamped_i64_from_usize(n))
    }

    /// `charter.record.found`.
    pub fn record_found(&self, v: bool) -> &Self {
        self.set(ATTR_CHARTER_RECORD_FOUND, v)
    }

    /// `charter.error.code`.
    pub fn error_code(&self, code: &str) -> &Self {
        self.set(ATTR_CHARTER_ERROR_CODE, code.to_owned())
    }

    /// `db.response.rows`.
    pub fn db_rows(&self, n: u64) -> &Self {
        self.set(ATTR_DB_RESPONSE_ROWS, clamped_i64_from_u64(n))
    }

    /// `db.query.text`. Callers should gate this on
    /// [`Telemetry::capture_sql`] since query text can carry sensitive
    /// literals.
    pub fn db_statement(&self, sql: &str) -> &Self {
        self.set(ATTR_DB_QUERY_TEXT, sql.to_owned())
    }

    /// Set `exception.type` and `exception.message`, and mark the span
    /// status as an OpenTelemetry error.
    pub fn error(&self, kind: &str, message: &str) -> &Self {
        self.set(ATTR_EXCEPTION_TYPE, kind.to_owned());
        self.set(ATTR_EXCEPTION_MESSAGE, message.to_owned());
        self.span.set_status(Status::error(message.to_owned()));
        self
    }

    /// Run a future inside this span via [`tracing::Instrument`]. The only
    /// async entry point — see the type-level doc comment for why there is
    /// deliberately no way to hold an entered guard across an `.await`.
    pub async fn run<F: Future>(&self, fut: F) -> F::Output {
        fut.instrument(self.span.clone()).await
    }

    /// Run a synchronous closure inside this span.
    pub fn in_scope<T>(&self, f: impl FnOnce() -> T) -> T {
        self.span.in_scope(f)
    }
}

fn clamped_i64_from_usize(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn clamped_i64_from_u64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Build the `tracing::Span` behind every `Telemetry` span method. The
/// macro-literal span name is irrelevant to observers: the `otel.name`
/// field overrides the name `tracing-opentelemetry` reports to exporters,
/// which is how a dynamically computed name (`"GET /v1/users/{id}"`,
/// `"charter.handler.update"`, `"db.select"`) reaches a tool with a fixed
/// compile-time macro API.
pub(crate) fn dynamic_span(otel_name: &str) -> tracing::Span {
    tracing::info_span!(target: "otel", "charter.span", otel.name = %otel_name)
}

/// Tag a freshly-built span with the HTTP attributes `Telemetry::http_span`
/// promises. Shared by `Otel` and `Recorder` so the two cannot drift.
pub(crate) fn tag_http_span(scope: &Scope, method: &str, route: &str) {
    scope.method(method);
    scope.route(route);
}

/// Tag a freshly-built span with the resource-handler attributes
/// `Telemetry::resource_span` promises.
pub(crate) fn tag_resource_span(scope: &Scope, action: &str, resource: &str) {
    scope.action(action);
    scope.resource(resource);
}

/// Tag a freshly-built span with the database attributes
/// `Telemetry::db_span` promises.
pub(crate) fn tag_db_span(scope: &Scope, op: DbOperation, table: Option<&str>) {
    scope.set(ATTR_DB_SYSTEM, DB_SYSTEM_POSTGRESQL);
    scope.set(ATTR_DB_OPERATION, op.as_str());
    if let Some(table) = table {
        scope.set(ATTR_DB_SQL_TABLE, table.to_owned());
    }
}

/// Milliseconds, as an `f64`, the unit every duration metric records in.
pub(crate) fn duration_ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The attribute set `Telemetry::record_http_request` emits on both the
/// counter and the histogram. Shared by `Otel` and `Recorder` so the two
/// emit identical events.
pub(crate) fn http_request_attrs(m: &HttpRequestMetric<'_>) -> Vec<(&'static str, String)> {
    vec![
        (ATTR_HTTP_METHOD, m.method.to_owned()),
        (ATTR_HTTP_STATUS_CODE, m.status.to_string()),
        (ATTR_HTTP_ROUTE, m.route.to_owned()),
    ]
}

/// The attribute set `Telemetry::record_db_query` emits on both the
/// counter and the histogram. Shared by `Otel` and `Recorder` so the two
/// emit identical events.
pub(crate) fn db_query_attrs(m: &DbQueryMetric<'_>) -> Vec<(&'static str, String)> {
    let mut attrs = vec![(ATTR_DB_OPERATION, m.operation.as_str().to_owned())];
    if let Some(table) = m.table {
        attrs.push((ATTR_DB_SQL_TABLE, table.to_owned()));
    }
    attrs
}

/// Classification of a database operation, used to name and tag `db.*`
/// spans and metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbOperation {
    /// A `SELECT` query.
    Select,
    /// An `INSERT` statement.
    Insert,
    /// An `UPDATE` statement.
    Update,
    /// A `DELETE` statement.
    Delete,
    /// A row-count query, issued by the `Database::count` port method.
    /// Never inferred by [`DbOperation::from_sql`] — callers pass it
    /// explicitly.
    Count,
    /// A connectivity probe, issued by the `Database::ping` port method.
    /// Never inferred by [`DbOperation::from_sql`] — callers pass it
    /// explicitly.
    Ping,
    /// Anything that doesn't classify as one of the above.
    Other,
}

impl DbOperation {
    /// The `db.operation` attribute value: `"select"`, `"insert"`, ...
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Insert => "insert",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Count => "count",
            Self::Ping => "ping",
            Self::Other => "other",
        }
    }

    /// The span name a [`Telemetry::db_span`] call opens for this
    /// operation: `"db.select"`, `"db.insert"`, ..., or the generic
    /// `"db.query"` for [`DbOperation::Other`].
    #[must_use]
    pub const fn span_name(self) -> &'static str {
        match self {
            Self::Select => "db.select",
            Self::Insert => "db.insert",
            Self::Update => "db.update",
            Self::Delete => "db.delete",
            Self::Count => "db.count",
            Self::Ping => "db.ping",
            Self::Other => "db.query",
        }
    }

    /// Classify a raw SQL statement by its leading keyword, skipping
    /// leading whitespace and `--` line / `/* */` block comments first.
    /// Matching is case-insensitive. `SELECT count(...)` classifies as
    /// [`DbOperation::Select`], not [`DbOperation::Count`] — `Count` exists
    /// only for the explicit `Database::count` port method. Anything
    /// unrecognized classifies as [`DbOperation::Other`].
    #[must_use]
    pub fn from_sql(sql: &str) -> Self {
        let mut rest = sql;
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("--") {
                // `split_once` cuts on a char boundary, so multi-byte text in
                // a comment can never split mid-codepoint the way byte
                // indexing would.
                rest = after.split_once('\n').map_or("", |(_, tail)| tail);
                continue;
            }
            if let Some(after) = rest.strip_prefix("/*") {
                rest = after.split_once("*/").map_or("", |(_, tail)| tail);
                continue;
            }
            break;
        }

        // The leading run of ASCII letters, up to the first character that
        // can't be part of a keyword. Splitting rather than slicing keeps
        // this boundary-safe for any input.
        let keyword = rest
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or_default();

        if keyword.eq_ignore_ascii_case("select") {
            Self::Select
        } else if keyword.eq_ignore_ascii_case("insert") {
            Self::Insert
        } else if keyword.eq_ignore_ascii_case("update") {
            Self::Update
        } else if keyword.eq_ignore_ascii_case("delete") {
            Self::Delete
        } else {
            Self::Other
        }
    }
}

/// How the current principal authenticated, for the `charter.auth.method`
/// span attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    /// The install/setup admin bootstrap token.
    AdminToken,
    /// A long-lived API key.
    ApiKey,
    /// A cookie-backed session.
    Session,
    /// No principal was resolved.
    Anonymous,
}

impl AuthMethod {
    /// The `charter.auth.method` attribute value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdminToken => "admin_token",
            Self::ApiKey => "api_key",
            Self::Session => "session",
            Self::Anonymous => "anonymous",
        }
    }
}

/// Arguments to [`Telemetry::record_http_request`].
#[derive(Debug, Clone)]
pub struct HttpRequestMetric<'a> {
    /// HTTP method (`"GET"`, `"POST"`, ...).
    pub method: &'a str,
    /// The effective route, resource-substituted when known
    /// (`/v1/users/{id}`).
    pub route: &'a str,
    /// HTTP response status code.
    pub status: u16,
    /// Total request handling time.
    pub duration: std::time::Duration,
}

/// Arguments to [`Telemetry::record_db_query`].
#[derive(Debug, Clone)]
pub struct DbQueryMetric<'a> {
    /// The classified operation.
    pub operation: DbOperation,
    /// The table name, when the caller knows it structurally (not always
    /// derivable from raw SQL text).
    pub table: Option<&'a str>,
    /// Total query execution time.
    pub duration: std::time::Duration,
}

/// A W3C trace context, serializable so it survives a queue hop (stored on
/// a job row, replayed by a worker).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TraceContext {
    /// The W3C `traceparent` header value:
    /// `{version}-{trace-id}-{parent-id}-{trace-flags}`.
    pub traceparent: String,
    /// The W3C `tracestate` header value, if the propagator carried one.
    pub tracestate: Option<String>,
}

impl TraceContext {
    /// The 32 hex-character trace id (field 1 of `traceparent`), or `None`
    /// if the field is missing or not exactly 32 hex characters.
    #[must_use]
    pub fn trace_id(&self) -> Option<&str> {
        let field = self.traceparent.split('-').nth(1)?;
        is_lowercase_hex_of_len(field, 32).then_some(field)
    }

    /// The 16 hex-character parent span id (field 2 of `traceparent`), or
    /// `None` if the field is missing or not exactly 16 hex characters.
    #[must_use]
    pub fn span_id(&self) -> Option<&str> {
        let field = self.traceparent.split('-').nth(2)?;
        is_lowercase_hex_of_len(field, 16).then_some(field)
    }
}

fn is_lowercase_hex_of_len(s: &str, len: usize) -> bool {
    s.len() == len && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// An in-memory carrier for `opentelemetry::propagation::{Injector,
/// Extractor}`, used to bridge the globally-installed propagator into a
/// [`TraceContext`] and back.
struct MapCarrier(HashMap<String, String>);

impl Injector for MapCarrier {
    fn set(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
}

impl Extractor for MapCarrier {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }
}

/// The `trace_context()` implementation shared by every real `Telemetry`
/// backend: inject the active span's context via the globally-installed
/// propagator, and read back `traceparent`/`tracestate`.
pub(crate) fn trace_context_from_current() -> Option<TraceContext> {
    let cx = tracing::Span::current().context();
    let mut carrier = MapCarrier(HashMap::new());
    global::get_text_map_propagator(|propagator| propagator.inject_context(&cx, &mut carrier));

    let traceparent = carrier.0.remove(TRACEPARENT_HEADER)?;
    let tracestate = carrier.0.remove(TRACESTATE_HEADER);
    Some(TraceContext {
        traceparent,
        tracestate,
    })
}

/// Build a span parented to a trace captured in another process.
///
/// The parent is set here, on a span that has been *built but not entered* —
/// which is the only moment it can be. `tracing-opentelemetry` starts the
/// underlying `OTel` span the first time the `tracing` span is entered, and
/// rejects `set_parent` after that with "Span has already been started".
/// An earlier design re-parented `Span::current()` from inside the job
/// handler; it failed on every call and logged a warning nobody read, so
/// queue-hop traces were silently never linked.
pub(crate) fn build_linked_span(name: &str, cx: &TraceContext) -> tracing::Span {
    let mut carrier = MapCarrier(HashMap::new());
    carrier
        .0
        .insert(TRACEPARENT_HEADER.to_owned(), cx.traceparent.clone());
    if let Some(tracestate) = &cx.tracestate {
        carrier
            .0
            .insert(TRACESTATE_HEADER.to_owned(), tracestate.clone());
    }

    let parent_cx = global::get_text_map_propagator(|propagator| propagator.extract(&carrier));
    let span = dynamic_span(name);
    if let Err(err) = span.set_parent(parent_cx) {
        tracing::warn!(error = %err, "failed to link span to the incoming trace context");
    }
    span
}

/// Lock a mutex, recovering the guard from a poisoned lock instead of
/// panicking. A previous panic while holding the lock means the protected
/// data might be in a torn state, but for telemetry bookkeeping (event
/// buffers, span attribute caches) a stale-but-present value beats crashing
/// the caller.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::{DbOperation, TraceContext};

    #[test]
    fn classifies_uppercase_select() {
        assert_eq!(
            DbOperation::from_sql("SELECT * FROM users"),
            DbOperation::Select
        );
    }

    #[test]
    fn classifies_lowercase_insert() {
        assert_eq!(
            DbOperation::from_sql("insert into users (id) values ($1)"),
            DbOperation::Insert
        );
    }

    #[test]
    fn skips_leading_whitespace() {
        assert_eq!(
            DbOperation::from_sql("   \n\t UPDATE users SET name = $1"),
            DbOperation::Update
        );
    }

    #[test]
    fn skips_leading_line_comment() {
        assert_eq!(
            DbOperation::from_sql("-- pick a row\nSELECT * FROM users"),
            DbOperation::Select
        );
    }

    #[test]
    fn skips_leading_block_comment() {
        assert_eq!(
            DbOperation::from_sql("/* pick a row */ DELETE FROM users WHERE id = $1"),
            DbOperation::Delete
        );
    }

    #[test]
    fn select_count_classifies_as_select_not_count() {
        assert_eq!(
            DbOperation::from_sql("SELECT count(*) FROM users"),
            DbOperation::Select
        );
    }

    #[test]
    fn unrecognized_statement_classifies_as_other() {
        assert_eq!(
            DbOperation::from_sql("VACUUM ANALYZE users"),
            DbOperation::Other
        );
        assert_eq!(DbOperation::from_sql(""), DbOperation::Other);
    }

    #[test]
    fn trace_id_and_span_id_parse_a_valid_traceparent() {
        let cx = TraceContext {
            traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned(),
            tracestate: None,
        };
        assert_eq!(cx.trace_id(), Some("4bf92f3577b34da6a3ce929d0e0e4736"));
        assert_eq!(cx.span_id(), Some("00f067aa0ba902b7"));
    }

    #[test]
    fn trace_id_and_span_id_reject_a_malformed_traceparent() {
        let too_few_fields = TraceContext {
            traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736".to_owned(),
            tracestate: None,
        };
        assert_eq!(
            too_few_fields.trace_id(),
            Some("4bf92f3577b34da6a3ce929d0e0e4736")
        );
        assert_eq!(too_few_fields.span_id(), None);

        let wrong_length_trace_id = TraceContext {
            traceparent: "00-abcd-00f067aa0ba902b7-01".to_owned(),
            tracestate: None,
        };
        assert_eq!(wrong_length_trace_id.trace_id(), None);

        let wrong_length_span_id = TraceContext {
            traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-abcd-01".to_owned(),
            tracestate: None,
        };
        assert_eq!(wrong_length_span_id.span_id(), None);
    }
}
