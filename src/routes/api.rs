use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::auth_tokens;

pub fn routes(route: &mut Router) {
    route
        .prefix("/auth")
        .middleware(Throttle::per_minute(10).bucket("auth-token"))
        .group(|route| {
            route.post("/token", auth_tokens::store);
        });

    route.delete("/auth/token", auth_tokens::destroy);
}
