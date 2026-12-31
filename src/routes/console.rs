use laravel::auth::Authenticate;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::{assistant, console};
use crate::http::middleware::require_console_admin;

pub fn routes(route: &mut Router) {
    route
        .middleware(Authenticate)
        .middleware(require_console_admin)
        .group(|route| {
            route.get("/console", console::dashboard::index);

            // Resources & schema
            route.get("/console/resources", console::resources::index);
            route.post("/console/resources", console::resources::store);
            route.get("/console/resources/{name}", console::resources::show);
            route.get("/console/resources/{name}/settings", console::resources::settings);
            route.patch("/console/resources/{name}", console::resources::update);
            route.delete("/console/resources/{name}", console::resources::destroy);

            // Field bindings on a resource
            route.post("/console/resources/{name}/fields", console::bindings::store);
            route.patch("/console/resources/{name}/fields/{field}", console::bindings::update);
            route.delete("/console/resources/{name}/fields/{field}", console::bindings::destroy);
            route.patch("/console/resources/{name}/layout", console::bindings::reorder);

            // Fields
            route.get("/console/fields", console::fields::index);
            route.post("/console/fields", console::fields::store);
            route.patch("/console/fields/{id}", console::fields::update);
            route.delete("/console/fields/{id}", console::fields::destroy);

            // Records
            route.get(
                "/console/resources/{name}/relation-options",
                console::relation_options::index,
            );
            route.get("/console/resources/{name}/records", console::records::index);
            route.get("/console/resources/{name}/records/create", console::records::create);
            route.post("/console/resources/{name}/records", console::records::store);
            route.get("/console/resources/{name}/records/{id}", console::records::edit);
            route.patch("/console/resources/{name}/records/{id}", console::records::update);
            route.delete("/console/resources/{name}/records/{id}", console::records::destroy);

            // Roles & permissions
            route.get("/console/permissions", console::permissions::index);
            route.post("/console/permissions", console::permissions::store);
            route.patch("/console/permissions/{id}", console::permissions::update);
            route.delete("/console/permissions/{id}", console::permissions::destroy);
            route.post("/console/roles", console::roles::store);
            route.patch("/console/roles/{id}", console::roles::update);
            route.delete("/console/roles/{id}", console::roles::destroy);

            // Users & API tokens
            route.get("/console/users", console::users::index);
            route.post("/console/users", console::users::store);
            route.post("/console/users/bulk", console::users::bulk);
            route.patch("/console/users/{id}", console::users::update);

            route.get("/console/tokens", console::tokens::index);
            route.post("/console/tokens", console::tokens::store);
            route.delete("/console/tokens/{id}", console::tokens::destroy);

            // Profile
            route.get("/console/profile", console::profile::show);
            route.patch("/console/profile", console::profile::update);
            route
                .put("/console/profile/password", console::profile::update_password)
                .middleware(Throttle::per_minute(10).bucket("profile-password"));
            route
                .post("/console/profile/tokens", console::profile::store_token)
                .middleware(Throttle::per_minute(10).bucket("profile-token"));
            route.delete("/console/profile/tokens/{id}", console::profile::destroy_token);

            // Assistant
            route.get("/console/assistant", assistant::index);
            route.get("/console/assistant/metrics", assistant::metrics::index);
            route.post("/console/assistant/messages", assistant::messages::store);
            route.delete(
                "/console/assistant/conversations/{id}",
                assistant::conversations::destroy,
            );
            route.post(
                "/console/assistant/conversations/{id}/stopped-runs",
                assistant::stopped_runs::store,
            );
            route.get("/console/assistant/settings", assistant::settings::show);
            route.patch("/console/assistant/settings", assistant::settings::update);
            route.post("/console/assistant/system-keys", assistant::system_keys::store);
            route.patch("/console/assistant/system-keys/{id}", assistant::system_keys::update);
            route.delete("/console/assistant/system-keys/{id}", assistant::system_keys::destroy);
            route.post("/console/assistant/keys", assistant::keys::store);
            route.patch("/console/assistant/keys/{id}", assistant::keys::update);
            route.delete("/console/assistant/keys/{id}", assistant::keys::destroy);

            // System: webhooks, audit ledger & charter.toml
            route.get("/console/webhooks", console::webhooks::index);
            route.post("/console/webhooks", console::webhooks::store);
            route.get("/console/webhooks/{webhook}", console::webhooks::show);
            route.patch("/console/webhooks/{webhook}", console::webhooks::update);
            route.delete("/console/webhooks/{webhook}", console::webhooks::destroy);
            route.post("/console/webhooks/{webhook}/tests", console::webhook_tests::store);
            route.post(
                "/console/webhook-deliveries/{id}/retries",
                console::webhook_delivery_retries::store,
            );

            route.get("/console/ledger", console::ledger::index);
            route.get("/console/config", console::config::show);
            route.get("/console/config/export", console::config::export);
            route.post("/console/config/validate", console::config::validate);
            route.post("/console/config/import", console::config::import);
        });
}
