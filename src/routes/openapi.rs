use laravel::prelude::*;

use crate::http::handlers::openapi;

/// The generated spec and the API catalog. Registered only when OpenAPI is enabled.
pub fn routes(route: &mut Router) {
    route.get("/openapi.json", openapi::json);
    route.get("/openapi.yaml", openapi::yaml);
    route.get("/.well-known/api-catalog", openapi::catalog);
}
