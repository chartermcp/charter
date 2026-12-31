use laravel::foundation::ApplicationBuilder;
use laravel::head::{Head, Icon, ImageType, Robots};
use laravel::http::middleware::TokenMismatch;
use laravel::prelude::*;
use laravel::rate_limit::TooManyAttempts;
use laravel::{Application, inertia, model};
use serde_json::json;

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::providers::{AutoMigrateServiceProvider, LicenseServiceProvider, WebhookServiceProvider};
use crate::routes;
use crate::support::ledger;
use crate::support::registry::{self, Registry};

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AutoMigrateServiceProvider);
            providers.add(LicenseServiceProvider);
            providers.add(WebhookServiceProvider);
        })
        .with_schema(laravel::db::schema!("database/schema"))
        .with_migrations(migrations())
        .with_config(|config, env| {
            crate::support::frontend::attach(config, env);
        })
        .with_services(|app| {
            app.singleton(async |_| Ok(Registry::default()));
        })
        .with_events(|events, _| {
            ledger::register(events);
            registry::register(events);
        })
        .with_ticks(|ticks, _| crate::console::ticks(ticks))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, config| {
            let charter = config.section::<crate::config::charter::Charter>();
            let docs_enabled = !charter.disable_docs;
            let openapi_enabled = !charter.disable_openapi;
            let llms_enabled = !charter.disable_llms;
            let console_enabled = !charter.disable_console;

            routing
                .web(move |route| routes::web::routes(route, console_enabled))
                .api(routes::api::routes)
                .routes(routes::v1::routes)
                .routes(routes::mcp::routes)
                .channels(routes::channels::routes)
                .health("/up");

            if docs_enabled {
                routing.routes(routes::docs::routes);
            }

            if openapi_enabled {
                routing.routes(routes::openapi::routes);
            }

            if llms_enabled {
                routing.routes(move |route| routes::llms::routes(route, docs_enabled));
            }
        })
        .with_middleware(|middleware, config| {
            let proxies = config.section::<crate::config::charter::Charter>().trusted_proxies();
            if !proxies.is_empty()
                && let Err(error) = middleware.try_trust_proxies(proxies)
            {
                panic!("invalid CHARTER_TRUSTED_PROXIES: {error}");
            }

            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
        .with_head(|head, _| {
            head.defaults(
                Head::new()
                    .icon(Icon::new("/favicon.ico").sizes("32x32"))
                    .icon(Icon::new("/favicon.svg").mime(ImageType::Svg))
                    .apple_touch_icon(Icon::new("/apple-touch-icon.png").sizes("180x180")),
            );
            head.errors(Head::new().robots([Robots::NoIndex, Robots::Follow]));
        })
        .with_errors(|errors, _| {
            errors.render(|_: &TokenMismatch, request, _| {
                if request.header("X-Inertia").is_some() {
                    return Some(
                        Redirect::back()
                            .status(303)
                            .with("status", "The page expired. Please try again.")
                            .into_response(),
                    );
                }

                None
            });
            errors.respond(|response, _error, request| {
                if request.path().ends_with(".md") && response.status() == StatusCode::NOT_FOUND {
                    return crate::http::handlers::llms::markdown_not_found(request.path());
                }

                response
            });
            errors.render(|error: &TooManyAttempts, request, status| {
                if !wants_json_api_throttle(request) {
                    return None;
                }

                Some(
                    (
                        status,
                        Json(json!({
                            "errors": [{
                                "status": "429",
                                "code": "too_many_requests",
                                "title": "Too Many Requests",
                                "detail": error.to_string(),
                            }]
                        })),
                    )
                        .into_response()
                        .with_header("content-type", "application/vnd.api+json"),
                )
            });
        })
}

pub fn create() -> Application {
    configure().create()
}

fn wants_json_api_throttle(request: &Request) -> bool {
    let path = request.path();
    if path == "/api" || path.starts_with("/api/") || path == "/v1" || path.starts_with("/v1/") {
        return true;
    }

    request.wants_json()
        || request
            .acceptable_types()
            .iter()
            .any(|kind| kind == "application/json" || kind == "application/vnd.api+json" || kind.ends_with("+json"))
}
