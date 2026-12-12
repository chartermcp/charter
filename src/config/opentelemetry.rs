use laravel::config::opentelemetry::OpenTelemetry;
use laravel::config::{self, Env};

/// Name every exported span is grouped under, whatever `OTEL_SERVICE_NAME` says.
pub const SERVICE_NAME: &str = "charter";

#[config::section]
fn opentelemetry(env: &Env) -> OpenTelemetry {
    from_env(env)
}

/// Read the framework's OpenTelemetry settings, then pin the service name and drop an endpoint
/// the exporter could not start with.
pub fn from_env(env: &Env) -> OpenTelemetry {
    let mut otel = OpenTelemetry::from_env(env);

    otel.service_name = Some(SERVICE_NAME.to_owned());
    otel.resource_attributes.remove("service.name");

    // A malformed endpoint would stop the CLI at startup; a typo should only turn export off.
    otel.endpoint = otel.endpoint.filter(|endpoint| is_http_url(endpoint));

    otel
}

/// The exporter receives the endpoint as written, so surrounding whitespace must not pass.
fn is_http_url(endpoint: &str) -> bool {
    endpoint.starts_with("http://") || endpoint.starts_with("https://")
}
