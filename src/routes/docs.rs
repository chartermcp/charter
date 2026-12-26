use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::docs;
use crate::http::middleware::HandleInertiaRequests;

/// Human-readable API docs. Registered outside the web group so public docs stay cookieless.
pub fn routes(route: &mut Router) {
    route
        .middleware(inertia::middleware(HandleInertiaRequests))
        .group(|route| {
            route.get("/docs", docs::index);
            route.get("/docs/errors", docs::errors);
            route.get("/docs/{name}/{action}", docs::action);
            route.get("/docs/{name}", docs::show);
        });
}
