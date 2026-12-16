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
            let charter = config.section::<crate::config::charter::Charter>();
            let docs_enabled = !charter.disable_docs;
            let openapi_enabled = !charter.disable_openapi;

            routing
                .web(move |route| routes::web::routes(route, docs_enabled))
                .api(routes::api::routes)
                .routes(routes::v1::routes)
                .routes(routes::mcp::routes)
                .channels(routes::channels::routes)
                .health("/up");

            if openapi_enabled {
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
