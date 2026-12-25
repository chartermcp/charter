use laravel::prelude::*;

use crate::http::handlers::llms;

/// Agent-facing Markdown. Registered when llms.txt is enabled.
///
/// HTML `/docs` routes already serve `.md` twins. Parameterized Markdown routes
/// are mounted only when those HTML routes are off, so `/docs/{name}` is not
/// registered twice.
pub fn routes(route: &mut Router, docs_enabled: bool) {
    route.get("/llms.txt", llms::index);
    route.get("/llms-full.txt", llms::full);
    route.get("/docs.md", llms::markdown_index);
    route.get("/docs/index.md", llms::markdown_index);
    route.get("/docs/errors.md", llms::markdown_errors);

    if !docs_enabled {
        route.get("/docs/{name}/{action}", llms::markdown_action);
        route.get("/docs/{name}", llms::markdown_show);
    }
}
