//! Askama template wrappers and the shared page "shell".
//!
//! Every page embeds a [`Shell`] (display name, version, nav, active resource)
//! so the header and left sidebar render identically across pages — `base.html`
//! references `{{ shell.* }}` and each page struct supplies it.

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use serde_json::Value;

use crate::build;
use crate::error::DocsError;
use crate::model::NavItem;

/// Chrome shared by every page: built once per request in the handler.
pub(crate) struct Shell {
    pub(crate) display_name: String,
    pub(crate) version: String,
    pub(crate) nav: Vec<NavItem>,
    /// Static entries for the Authentication sidebar section.
    pub(crate) auth_nav: Vec<NavItem>,
    /// Static entries for the Metadata (admin) sidebar section.
    pub(crate) metadata_nav: Vec<NavItem>,
    /// The active page: a resource name, an `auth/{slug}` or `metadata/{slug}`
    /// sentinel, or `None` on the landing page. The sentinels carry a `/` so the
    /// namespaces can't collide.
    pub(crate) current: Option<String>,
}

impl Shell {
    /// Build the shell from the resource list, marking the active nav entry.
    /// `display_name` and `version` are the Charter application name and version
    /// supplied by the router; the spec's own `info` block is intentionally not
    /// used for either (its `title`/`version` come from the `openapi` crate, not
    /// the operator's configuration).
    pub(crate) fn new(
        spec: &Value,
        display_name: &str,
        current: Option<String>,
        version: &str,
    ) -> Self {
        let mut nav = build::nav(spec);
        let mut auth_nav = build::auth_nav();
        let mut metadata_nav = build::metadata_nav();
        if let Some(active) = current.as_deref() {
            for item in nav
                .iter_mut()
                .chain(auth_nav.iter_mut())
                .chain(metadata_nav.iter_mut())
            {
                item.active = item.name == active;
            }
        }
        Self {
            display_name: display_name.to_owned(),
            version: version.to_owned(),
            nav,
            auth_nav,
            metadata_nav,
            current,
        }
    }
}

/// Render a template into an HTML response with the given status.
pub(crate) fn render<T: askama::Template>(
    template: &T,
    status: StatusCode,
) -> Result<Response, DocsError> {
    let body = template.render()?;
    Ok((status, Html(body)).into_response())
}

pub(crate) use tmpl::{
    AuthTemplate, LandingTemplate, MetadataTemplate, NotFoundTemplate, ResourceTemplate,
};

/// The `#[derive(Template)]` wrappers live in their own module so the broad
/// lint allowance needed for askama's generated code doesn't mask lints on the
/// surrounding hand-written logic.
mod tmpl {
    #![allow(clippy::all, clippy::pedantic, clippy::nursery)]

    use askama::Template;

    use super::Shell;
    use crate::model::{AuthPageDoc, NavItem, ResourceDoc, TocItem};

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
    #[template(path = "auth.html")]
    pub(crate) struct AuthTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) page: AuthPageDoc,
    }

    #[derive(Template)]
    #[template(path = "metadata.html")]
    pub(crate) struct MetadataTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) page: AuthPageDoc,
    }

    #[derive(Template)]
    #[template(path = "not_found.html")]
    pub(crate) struct NotFoundTemplate {
        pub(crate) shell: Shell,
        pub(crate) toc: Vec<TocItem>,
        pub(crate) message: String,
    }
}
