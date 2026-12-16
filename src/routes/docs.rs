use laravel::prelude::*;

use crate::http::handlers::docs;

/// Human-readable API docs. Registered on the web router when docs are enabled.
pub fn routes(route: &mut Router) {
    route.get("/docs", docs::index);
    route.get("/docs/errors", docs::errors);
    route.get("/docs/{name}/{action}", docs::action);
    route.get("/docs/{name}", docs::show);
}
