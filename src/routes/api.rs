use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::{account, auth_tokens};
use crate::http::middleware::authenticate_token;

pub fn routes(route: &mut Router) {
    route
        .prefix("/auth")
        .middleware(Throttle::per_minute(10).bucket("auth-token"))
        .group(|route| {
            route.post("/token", auth_tokens::store);
        });

    route
        .delete("/auth/token", auth_tokens::destroy)
        .middleware(authenticate_token);

    route
        .prefix("/users")
        .middleware(Throttle::per_minute(10).bucket("auth-signup"))
        .group(|route| {
            route.post("/", account::store);
        });

    route.prefix("/user").middleware(authenticate_token).group(|route| {
        route.get("/", account::show);
        route.patch("/", account::update);
        route
            .put("/password", account::update_password)
            .middleware(Throttle::per_minute(10).bucket("api-password"));
    });
}
