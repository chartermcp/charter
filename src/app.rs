use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::http::middleware::{HandleInertiaRequests, example_middleware};
use crate::models::User;
use crate::providers::AutoMigrateServiceProvider;
use crate::routes;
use crate::support::ledger;
use crate::support::registry::{self, Registry};

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AutoMigrateServiceProvider);
        })
        .with_schema(laravel::db::schema!("database/schema"))
        .with_migrations(migrations())
        .with_services(|app| {
            app.singleton(async |_| Ok(Registry::default()));
        })
        .with_events(|events, _| {
            ledger::register(events);
            registry::register(events);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, config| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .routes(routes::v1::routes)
                .routes(routes::mcp::routes)
                .channels(routes::channels::routes)
                .health("/up");

            if !config.section::<crate::config::charter::Charter>().disable_openapi {
                routing.routes(routes::openapi::routes);
            }
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests))
                    .append(example_middleware);
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
