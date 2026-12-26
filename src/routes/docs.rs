use laravel::cookie::EncryptCookies;
use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::docs;
use crate::http::middleware::{HandleInertiaRequests, ResumeExistingSession};

/// Human-readable API docs. Registered outside the web group so public docs stay cookieless.
/// An existing session cookie is loaded so SSO Try it can read a CSRF token.
pub fn routes(route: &mut Router) {
    route
        .middleware(EncryptCookies::default())
        .middleware(ResumeExistingSession)
        .middleware(inertia::middleware(HandleInertiaRequests))
        .group(|route| {
            route.get("/docs", docs::index);
            route.get("/docs/errors", docs::errors);
            route.get("/docs/{name}/{action}", docs::action);
            route.get("/docs/{name}", docs::show);
        });
}
