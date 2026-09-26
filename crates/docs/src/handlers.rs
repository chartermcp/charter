//! Axum handlers for the docs site.
//!
//! Each page handler loads the registry once, regenerates the spec, builds the
//! view-model, and renders an askama template. The CSS is embedded and served
//! from `/docs/assets/style.css`.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};

use crate::build;
use crate::error::DocsError;
use crate::load::{self, Loaded};
use crate::model::TocItem;
use crate::state::DocsState;
use crate::views::{
    self, AuthTemplate, LandingTemplate, NotFoundTemplate, RegistryTemplate, ResourceTemplate,
    Shell,
};

/// `GET /docs` — the introduction page and resource index.
pub(crate) async fn landing(State(state): State<DocsState>) -> Result<Response, DocsError> {
    let Loaded { spec, .. } = load::load(&state.db).await?;
    let nav = build::nav(&spec);
    let template = LandingTemplate {
        toc: landing_toc(),
        description: build::spec_description(&spec),
        resources: nav.clone(),
        shell: Shell::new(nav, &state.display_name, None, state.version),
    };
    views::render(&template, StatusCode::OK)
}

/// `GET /docs/{resource}` — a single resource's reference page, or a 404 page.
pub(crate) async fn resource(
    State(state): State<DocsState>,
    Path(name): Path<String>,
) -> Result<Response, DocsError> {
    let Loaded {
        spec,
        resources,
        fields,
    } = load::load(&state.db).await?;

    let nav = build::nav(&spec);
    if let Some(doc) = build::resource_doc(&spec, &resources, &fields, &name) {
        let template = ResourceTemplate {
            toc: build::resource_toc(&doc),
            shell: Shell::new(nav, &state.display_name, Some(name), state.version),
            resource: doc,
        };
        views::render(&template, StatusCode::OK)
    } else {
        let template = NotFoundTemplate {
            shell: Shell::new(nav, &state.display_name, None, state.version),
            toc: Vec::new(),
            message: format!("No resource named \u{201c}{name}\u{201d} is documented."),
        };
        views::render(&template, StatusCode::NOT_FOUND)
    }
}

/// `GET /docs/auth/{group}` — one auth reference page, or a 404 page.
pub(crate) async fn auth_page(
    State(state): State<DocsState>,
    Path(group): Path<String>,
) -> Result<Response, DocsError> {
    let Loaded { spec, .. } = load::load(&state.db).await?;
    let nav = build::nav(&spec);

    if let Some(page) = build::auth_page(&spec, &group) {
        let template = AuthTemplate {
            toc: build::auth_toc(&page),
            shell: Shell::new(
                nav,
                &state.display_name,
                Some(format!("auth/{group}")),
                state.version,
            ),
            page,
        };
        views::render(&template, StatusCode::OK)
    } else {
        let template = NotFoundTemplate {
            shell: Shell::new(nav, &state.display_name, None, state.version),
            toc: Vec::new(),
            message: format!("No authentication page named \u{201c}{group}\u{201d} is documented."),
        };
        views::render(&template, StatusCode::NOT_FOUND)
    }
}

/// `GET /docs/registry/{group}` — one admin-registry reference page, or a 404
/// page.
pub(crate) async fn registry_page(
    State(state): State<DocsState>,
    Path(group): Path<String>,
) -> Result<Response, DocsError> {
    let Loaded { spec, .. } = load::load(&state.db).await?;
    let nav = build::nav(&spec);

    if let Some(page) = build::registry_page(&spec, &group) {
        let template = RegistryTemplate {
            toc: build::registry_toc(&page),
            shell: Shell::new(
                nav,
                &state.display_name,
                Some(format!("registry/{group}")),
                state.version,
            ),
            page,
        };
        views::render(&template, StatusCode::OK)
    } else {
        let template = NotFoundTemplate {
            shell: Shell::new(nav, &state.display_name, None, state.version),
            toc: Vec::new(),
            message: format!("No registry page named \u{201c}{group}\u{201d} is documented."),
        };
        views::render(&template, StatusCode::NOT_FOUND)
    }
}

/// `GET /docs/metadata/{group}` — permanent redirect to the renamed registry
/// path so old bookmarks keep working.
pub(crate) async fn metadata_redirect(Path(group): Path<String>) -> Redirect {
    Redirect::permanent(&format!("/docs/registry/{group}"))
}

/// `GET /docs/assets/style.css` — the embedded stylesheet.
pub(crate) async fn style_css() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/css; charset=utf-8"),
        )],
        include_str!("../assets/style.css"),
    )
}

/// Static "On this page" anchors for the landing page, matching its section
/// ids in `landing.html`.
fn landing_toc() -> Vec<TocItem> {
    [
        ("introduction", "Introduction"),
        ("base-url", "Base URL"),
        ("authentication", "Authentication"),
        ("pagination", "Pagination"),
        ("filtering", "Filtering & sorting"),
        ("resources", "Resources"),
        ("administration", "Administration"),
    ]
    .into_iter()
    .map(|(anchor, label)| TocItem {
        anchor: anchor.to_owned(),
        label: label.to_owned(),
        level: 1,
    })
    .collect()
}
