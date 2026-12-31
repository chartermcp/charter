use laravel::prelude::*;

use crate::http::handlers::{auth_users, records, resources};
use crate::http::middleware::{authenticate_token, authorize_resource};

/// Every enabled resource, served at `/v1/{resource}`.
pub fn routes(route: &mut Router) {
    route.get("/v1", resources::index);
    route
        .get("/v1/auth_users", auth_users::index)
        .middleware(authenticate_token);
    route.options("/v1/{resource}", records::options_collection);
    route.options("/v1/{resource}/{id}", records::options_member);

    route.prefix("/v1").middleware(authorize_resource).group(|route| {
        route.get("/{resource}", records::index);
        route.post("/{resource}", records::store);
        route.get("/{resource}/{id}", records::show);
        route.put("/{resource}/{id}", records::update);
        route.patch("/{resource}/{id}", records::update);
        route.delete("/{resource}/{id}", records::destroy);
    });
}
