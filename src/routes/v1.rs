use laravel::prelude::*;

use crate::http::handlers::{records, resources};
use crate::http::middleware::authorize_resource;

/// Every enabled resource, served at `/v1/{resource}`.
pub fn routes(route: &mut Router) {
    route.get("/v1", resources::index);

    route.prefix("/v1").middleware(authorize_resource).group(|route| {
        route.get("/{resource}", records::index);
        route.post("/{resource}", records::store);
        route.get("/{resource}/{id}", records::show);
        route.put("/{resource}/{id}", records::update);
        route.patch("/{resource}/{id}", records::update);
        route.delete("/{resource}/{id}", records::destroy);
    });
}
