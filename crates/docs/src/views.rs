//! Askama template wrappers and the shared page "shell".
//!
//! Every page embeds a [`Shell`] (brand, version, nav, active resource) so the
//! header and left sidebar render identically across pages — `base.html`
//! references `{{ shell.* }}` and each page struct supplies it.

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use serde_json::Value;

use crate::build;
use crate::error::DocsError;
use crate::model::NavItem;

/// Chrome shared by every page: built once per request in the handler.
pub(crate) struct Shell {
    pub(crate) brand: String,
    pub(crate) version: String,
    pub(crate) nav: Vec<NavItem>,
    /// The active resource name, or `None` on the landing page.
    pub(crate) current: Option<String>,
}

impl Shell {
    /// Build the shell from the spec's `info` block and resource list, marking
    /// the active nav entry. `version` is the Snaapi application version
    /// supplied by the router (the spec's `info.version` is the `openapi`
    /// crate's version, so it's intentionally not used here).
    pub(crate) fn new(spec: &Value, current: Option<String>, version: &str) -> Self {
        let mut nav = build::nav(spec);
        if let Some(active) = current.as_deref() {
            for item in &mut nav {
                item.active = item.name == active;
            }
        }
        Self {
            brand: info_str(spec, "title", "API"),
            version: version.to_owned(),
            nav,
            current,
        }
    }
}

fn info_str(spec: &Value, key: &str, default: &str) -> String {
    spec.get("info")
        .and_then(|info| info.get(key))
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_owned()
}

/// Render a template into an HTML response with the given status.
pub(crate) fn render<T: askama::Template>(
    template: &T,
    status: StatusCode,
) -> Result<Response, DocsError> {
    let body = template.render()?;
    Ok((status, Html(body)).into_response())
}

pub(crate) use tmpl::{LandingTemplate, NotFoundTemplate, ResourceTemplate};

/// The `#[derive(Template)]` wrappers live in their own module so the broad
/// lint allowance needed for askama's generated code doesn't mask lints on the
/// surrounding hand-written logic.
mod tmpl {
    #![allow(clippy::all, clippy::pedantic, clippy::nursery)]

    use askama::Template;

    use super::Shell;
    use crate::model::{NavItem, ResourceDoc, TocItem};

    #[derive(Template)]
    #[template(path = "landing.html")]
    pub(crate) struct LandingTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) description: String,
        pub(crate) resources: Vec<NavItem>,
    }

    #[derive(Template)]
    #[template(path = "resource.html")]
    pub(crate) struct ResourceTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) resource: ResourceDoc,
    }

    #[derive(Template)]
    #[template(path = "not_found.html")]
    pub(crate) struct NotFoundTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) message: String,
    }
}
