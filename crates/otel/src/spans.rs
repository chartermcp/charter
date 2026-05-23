//! Span helpers.
//!
//! `Otel::span("name")` returns a builder that lets you stack attributes
//! before entering. Internally it produces a [`tracing::Span`] at INFO level;
//! the `tracing-opentelemetry` layer (installed by [`crate::OtelBuilder`])
//! forwards it to the `OTel` tracer, and dynamic attributes are attached via
//! the `OTel` span extension trait.

use opentelemetry::{KeyValue, Value};
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// Fluent builder for a span. Call [`SpanBuilder::enter`] to start the span;
/// drop the returned guard to close it.
#[must_use = "span builders do nothing until you call `.enter()` or `.start()`"]
pub struct SpanBuilder {
    name: &'static str,
    attrs: Vec<KeyValue>,
}

impl SpanBuilder {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            attrs: Vec::with_capacity(4),
        }
    }

    /// Attach an attribute that will be recorded on the underlying `OTel`
    /// span. Accepts string, bool, i64, f64, or any `Into<Value>`.
    pub fn attr(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.attrs.push(KeyValue::new(key, value.into()));
        self
    }

    /// Build the span (not yet entered). Use [`Span::in_scope`] to run code
    /// inside it, or `.enter()` to hold an entered guard.
    pub fn start(self) -> Span {
        let span = tracing::info_span!(target: "otel", "otel.span", otel.name = self.name);
        for kv in self.attrs {
            span.set_attribute(kv.key, kv.value);
        }
        span
    }

    /// Build and enter the span; the returned guard closes the span on drop.
    pub fn enter(self) -> tracing::span::EnteredSpan {
        self.start().entered()
    }
}
