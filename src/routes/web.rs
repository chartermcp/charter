use laravel::auth::{Auth, Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::{auth, social};
use crate::models::User;

pub fn routes(route: &mut Router, docs_enabled: bool, console_enabled: bool) {
    route.get("/", root);

    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/login", auth::login::show);
        route
            .post("/login", auth::login::store)
            .middleware(Throttle::per_minute(10).bucket("web-login"));

        route.get("/register", auth::register::show);
        route
            .post("/register", auth::register::store)
            .middleware(Throttle::per_minute(10).bucket("web-register"));

        route.get("/auth/{provider}/redirect", social::redirect);
        route.get("/auth/{provider}/callback", social::callback);
    });

    route.middleware(Authenticate).group(|route| {
        route.get("/account", auth::home::show);
        route.patch("/account", auth::account::update);
        route.put("/account/password", auth::account::update_password);
        route.post("/account/tokens", auth::tokens::store);
        route.delete("/account/tokens/{id}", auth::tokens::destroy);
        // Session-authenticated token issue for API clients after SSO login.
        route.post("/api/auth/token/session", auth::tokens::store_json);
        route.post("/logout", auth::logout::destroy);
    });

    if console_enabled {
        crate::routes::console::routes(route);
    }

    if docs_enabled {
        crate::routes::docs::routes(route);
    }

    route.fallback(async || laravel::abort(404));
}

async fn root(auth: Auth<User>) -> laravel::Result<Redirect> {
    if let Some(user) = auth.user().await? {
        let charter = crate::support::auth_gates::charter();
        if !charter.disable_console && user.has_role(&charter.admin_role).await? {
            return Ok(redirect!(crate::http::handlers::console::index));
        }
        Ok(redirect!(auth::home::show))
    } else {
        Ok(redirect!(auth::login::show))
    }
}
