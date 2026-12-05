//! Docs pages. Content comes from the live registry via [`crate::load`] and
//! [`crate::build`]; this module only renders it.

#![allow(clippy::empty_enums)] // topcoat path_param! marker enums
use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::router::request::uri;
use topcoat::router::{Slot, StatusCode, layout, page, path_param};
use topcoat::view::{View, attributes, component, view};

use crate::build;
use crate::components::badge::{BadgeVariant, badge};
use crate::components::breadcrumb::{
    breadcrumb, breadcrumb_item, breadcrumb_link, breadcrumb_list, breadcrumb_page, breadcrumb_separator,
};
use crate::components::button::{ButtonSize, ButtonVariant, button_variants};
use crate::components::card::{card, card_content, card_header};
use crate::components::separator::{SeparatorOrientation, separator};
use crate::components::sidebar::{
    SidebarCollapsible, sidebar, sidebar_content, sidebar_group, sidebar_group_content, sidebar_group_label,
    sidebar_header, sidebar_inset, sidebar_menu, sidebar_menu_button, sidebar_menu_item, sidebar_provider,
};
use crate::components::table::{table, table_body, table_cell, table_head, table_header, table_row};
use crate::error::DocsError;
use crate::load::Loaded;
use crate::loaded::request_loaded;
use crate::model::{NavItem, PropertyDoc, ResourceDoc, TocItem};
use crate::state::DocsState;
use crate::try_it::{code_block, operation_card, sign_in_controls, token_boot_script};

path_param!(group);
path_param!(resource);

fn lift(err: &DocsError) -> topcoat::Error {
    topcoat::Error::msg(err.to_string())
}

#[layout("/docs")]
pub(crate) async fn docs_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let state: &DocsState = context(cx);
    let display_name = state.display_name.clone();
    let version = state.version;
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let path = uri(cx).path().to_owned();
    let current = current_key(&path);
    let resources = mark(build::nav(&loaded.spec), current.as_deref());
    let auth = mark(build::auth_nav(), current.as_deref());
    let mcp = mark(build::mcp_nav(), current.as_deref());
    let registry = mark(build::registry_nav(), current.as_deref());
    let toc = toc_for(loaded, &path);
    let title = if display_name.is_empty() {
        "Documentation".to_owned()
    } else {
        format!("{display_name} Documentation")
    };
    let bits = usize::BITS.to_string();

    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
                <meta name="theme-color" media="(prefers-color-scheme: light)" content="#f7f7f9">
                <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#1a1b1f">
                <meta name="color-scheme" content="light dark">
                <title>(title)</title>
                <link rel="stylesheet" href="/docs/assets/style.css">
                <script>(token_boot_script())</script>
                <script src="/docs/assets/try.js"></script>
                <script type="module" src="/docs/assets/runtime.js" data-topcoat-usize-bits=(bits)></script>
            </head>
            <body>
                sidebar_provider(
                    sidebar(
                        collapsible: SidebarCollapsible::None,
                        sidebar_header(
                            <a href="/docs" class="px-2 text-sm font-semibold">(display_name.as_str())</a>
                        )
                        sidebar_content(
                            sidebar_group(
                                sidebar_group_content(
                                    sidebar_menu(
                                        sidebar_menu_item(
                                            sidebar_menu_button(
                                                href: Some("/docs"),
                                                active: current.is_none(),
                                                <span>"Introduction"</span>
                                            )
                                        )
                                    )
                                )
                            )
                            nav_group(label: "Authentication", items: &auth)
                            if !resources.is_empty() {
                                nav_group(label: "Resources", items: &resources)
                            }
                            nav_group(label: "MCP", items: &mcp)
                            nav_group(label: "Registry", items: &registry)
                        )
                    )
                    sidebar_inset(
                        sidebar_header(
                            <div class="flex w-full items-center gap-3">
                                <a href="/docs" class="font-semibold">(display_name.as_str())</a>
                                if !version.is_empty() {
                                    <span class="text-sm text-muted-foreground">"v" (version)</span>
                                }
                                <span class="flex-1"></span>
                                sign_in_controls()
                                separator(orientation: SeparatorOrientation::Vertical)
                                <a
                                    href="/openapi.json"
                                    class=(button_variants(ButtonVariant::Ghost, ButtonSize::Sm))
                                >
                                    "openapi.json"
                                </a>
                            </div>
                        )
                        <div class="flex min-w-0 flex-1">
                            <div class="min-w-0 flex-1 px-6 py-6">(slot)</div>
                            toc_aside(items: &toc)
                        </div>
                    )
                )
            </body>
        </html>
    })
}

#[page("/docs")]
pub(crate) async fn landing(cx: &Cx) -> Result<impl View> {
    let state: &DocsState = context(cx);
    let display_name = state.display_name.clone();
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let description = build::spec_description(&loaded.spec);
    let resources = build::nav(&loaded.spec);
    let registry = build::registry_nav();
    Ok(view! {
        <div class="flex flex-col gap-8">
            <header class="flex flex-col gap-2" id="introduction">
                <h1 class="text-2xl font-semibold">(display_name.as_str())</h1>
                <p class="text-muted-foreground">
                    "A JSON:API-compliant REST interface. Every resource below is generated from the live registry, so this documentation always matches the running schema."
                </p>
                if !description.is_empty() {
                    <p class="rounded-lg bg-foreground/5 p-3 text-sm">(description.as_str())</p>
                }
            </header>
            <section id="base-url" class="flex flex-col gap-2">
                <h2 class="text-lg font-semibold">"Base URL"</h2>
                <p>
                    "All resource endpoints are served under "
                    <code>"/v1"</code>
                    " and exchange the "
                    <code>"application/vnd.api+json"</code>
                    " media type."
                </p>
            </section>
            <section id="authentication" class="flex flex-col gap-2">
                <h2 class="text-lg font-semibold">"Authentication"</h2>
                <p>"Authenticated requests carry a bearer token:"</p>
                code_block(
                    label: "Header",
                    media_type: "text",
                    body: "Authorization: Bearer <token>",
                )
                <p>
                    "A token is a Charter-issued short-lived access token (from sign-in, `/api/auth/refresh`, or `/api/auth/exchange`), or a Charter API key. Resources that allow anonymous access can be read without one."
                </p>
                <p>
                    "See "
                    <a href="/docs/auth/sessions" class="underline">"Users & Sessions"</a>
                    " for the sign-up/sign-in flows and "
                    <a href="/docs/auth/api-keys" class="underline">"API Keys"</a>
                    " for minting and managing bearer credentials."
                </p>
            </section>
            <section id="pagination" class="flex flex-col gap-2">
                <h2 class="text-lg font-semibold">"Pagination"</h2>
                <p>
                    "List endpoints accept "
                    <code>"_limit"</code>
                    " (1–1000, default 100) and "
                    <code>"_offset"</code>
                    " (default 0). Responses include a "
                    <code>"meta"</code>
                    " object with "
                    <code>"total"</code>
                    ", "
                    <code>"pages"</code>
                    ", and "
                    <code>"currentPage"</code>
                    "."
                </p>
            </section>
            <section id="filtering" class="flex flex-col gap-2">
                <h2 class="text-lg font-semibold">"Filtering & sorting"</h2>
                <p>
                    "Filter list results with "
                    <code>"{field}__{operator}"</code>
                    " query parameters (for example "
                    <code>"price__gte=100000"</code>
                    " or "
                    <code>"title__ilike=loft"</code>
                    "). Sort with "
                    <code>"_sort=field"</code>
                    " (prefix "
                    <code>"-"</code>
                    " for descending) and project columns with "
                    <code>"fields=a,b,c"</code>
                    ". Each resource page lists the operators available for its fields."
                </p>
            </section>
            <section id="resources" class="flex flex-col gap-3">
                <h2 class="text-lg font-semibold">"Resources"</h2>
                if resources.is_empty() {
                    <p>
                        "No resources are registered yet. "
                        <a href="/docs/registry/resources" class="underline">"Create your first resource"</a>
                        " via the registry to expose a "
                        <code>"/v1/{name}"</code>
                        " collection, then return here for its reference docs."
                    </p>
                } else {
                    <div class="grid gap-3 sm:grid-cols-2">
                        for item in &resources {
                            doc_link(item: item, v1: true)
                        }
                    </div>
                }
            </section>
            <section id="administration" class="flex flex-col gap-3">
                <h2 class="text-lg font-semibold">"Administration"</h2>
                <p>
                    "The admin endpoints under "
                    <code>"/registry"</code>
                    " define resources, field definitions, the bindings that attach a field to a resource, permissions, webhooks, and the audit ledger. They require an admin bearer token. "
                    <a href="/docs/mcp" class="underline">"MCP"</a>
                    " serves record tools at "
                    <code>"POST /v1/mcp"</code>
                    " and operator tools at "
                    <code>"POST /mcp"</code>
                    "."
                </p>
                <div class="grid gap-3 sm:grid-cols-2">
                    for item in &registry {
                        doc_link(item: item, v1: false)
                    }
                </div>
            </section>
        </div>
    })
}

#[page("/docs/auth/{group}")]
pub(crate) async fn auth_page(cx: &Cx) -> Result<impl View> {
    let slug = group(cx).to_owned();
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let doc = build::auth_page(&loaded.spec, &slug);
    let message = format!("No authentication page named \u{201c}{slug}\u{201d} is documented.");
    Ok(view! {
        if let Some(doc) = doc {
            <div class="flex flex-col gap-6">
                page_heading(section: "Authentication", title: doc.label.as_str())
                <p class="text-muted-foreground">(doc.intro.as_str())</p>
                #[key(op.id.as_str())]
                for op in &doc.operations {
                    operation_card(op: op)
                }
            </div>
        } else {
            {
                (StatusCode::NOT_FOUND)
                <h1 class="text-2xl font-semibold">"Not found"</h1>
                <p class="mt-2 text-muted-foreground">(message)</p>
            }
        }
    })
}

/// `/docs/mcp`, or a not-found page when the spec has no MCP operations.
#[page("/docs/mcp")]
pub(crate) async fn mcp_page(cx: &Cx) -> Result<impl View> {
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let doc = build::mcp_page(&loaded.spec);
    Ok(view! {
        if let Some(doc) = doc {
            <div class="flex flex-col gap-6">
                page_heading(section: "MCP", title: doc.label.as_str())
                <p class="text-muted-foreground">(doc.intro.as_str())</p>
                #[key(op.id.as_str())]
                for op in &doc.operations {
                    operation_card(op: op)
                }
            </div>
        } else {
            {
                (StatusCode::NOT_FOUND)
                <h1 class="text-2xl font-semibold">"Not found"</h1>
                <p class="mt-2 text-muted-foreground">"MCP is not documented."</p>
            }
        }
    })
}

#[page("/docs/registry/{group}")]
pub(crate) async fn registry_page(cx: &Cx) -> Result<impl View> {
    let slug = group(cx).to_owned();
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let doc = build::registry_page(&loaded.spec, &slug);
    let message = format!("No registry page named \u{201c}{slug}\u{201d} is documented.");
    Ok(view! {
        if let Some(doc) = doc {
            <div class="flex flex-col gap-6">
                page_heading(section: "Registry", title: doc.label.as_str())
                <p class="text-muted-foreground">(doc.intro.as_str())</p>
                #[key(op.id.as_str())]
                for op in &doc.operations {
                    operation_card(op: op)
                }
            </div>
        } else {
            {
                (StatusCode::NOT_FOUND)
                <h1 class="text-2xl font-semibold">"Not found"</h1>
                <p class="mt-2 text-muted-foreground">(message)</p>
            }
        }
    })
}

#[page("/docs/{resource}")]
pub(crate) async fn resource_page(cx: &Cx) -> Result<impl View> {
    let name = resource(cx).to_owned();
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let doc = build::resource_doc(&loaded.spec, &loaded.resources, &loaded.fields, &name);
    let message = format!("No resource named \u{201c}{name}\u{201d} is documented.");
    Ok(view! {
        if let Some(doc) = doc.as_ref() {
            resource_body(doc: doc)
        } else {
            {
                (StatusCode::NOT_FOUND)
                <h1 class="text-2xl font-semibold">"Not found"</h1>
                <p class="mt-2 text-muted-foreground">(message)</p>
            }
        }
    })
}

#[component]
async fn resource_body(cx: &Cx, doc: &ResourceDoc) -> Result<impl View> {
    let collection = format!("/v1/{}", doc.name);
    Ok(view! {
        <div class="flex flex-col gap-8">
            page_heading(section: "Resources", title: doc.label.as_str())
            if let Some(description) = doc.description.as_deref() {
                <p class="text-muted-foreground">(description)</p>
            }
            <div class="flex items-center gap-2">
                badge(variant: BadgeVariant::Secondary, "resource")
                <code>(collection.as_str())</code>
            </div>
            <section id="properties" class="flex flex-col gap-3">
                <h2 class="text-lg font-semibold">"Properties"</h2>
                if doc.properties.is_empty() && doc.system_properties.is_empty() {
                    <p class="text-sm text-muted-foreground">"This resource has no documented fields."</p>
                } else {
                    property_table(rows: &doc.properties, system: false)
                    if !doc.system_properties.is_empty() {
                        <h3 class="text-sm font-medium">"System fields"</h3>
                        property_table(rows: &doc.system_properties, system: true)
                    }
                }
            </section>
            if !doc.filter_groups.is_empty() {
                <section id="filters" class="flex flex-col gap-3">
                    <h2 class="text-lg font-semibold">"Filters"</h2>
                    if !doc.structural_params.is_empty() {
                        table(
                            table_header(
                                table_row(
                                    table_head("Parameter")
                                    table_head("Description")
                                )
                            )
                            table_body(
                                for param in &doc.structural_params {
                                    table_row(
                                        table_cell(<code>(param.name.as_str())</code>)
                                        table_cell((param.description.as_str()))
                                    )
                                }
                            )
                        )
                    }
                    for group in &doc.filter_groups {
                        <div class="flex flex-col gap-1">
                            <p class="text-sm font-medium"><code>(group.field.as_str())</code></p>
                            <ul class="text-sm text-muted-foreground">
                                for param in &group.params {
                                    <li>
                                        <code>(param.name.as_str())</code>
                                        " — "
                                        (param.value_kind.as_str())
                                        ". "
                                        (param.description.as_str())
                                    </li>
                                }
                            </ul>
                        </div>
                    }
                </section>
            }
            #[key(op.id.as_str())]
            for op in &doc.operations {
                operation_card(op: op)
            }
        </div>
    })
}

#[component]
async fn property_table(cx: &Cx, rows: &[PropertyDoc], system: bool) -> Result<impl View> {
    Ok(view! {
        table(
            if !system {
                table_header(
                    table_row(
                        table_head("Field")
                        table_head("Type")
                        table_head("Required")
                        table_head("Constraints")
                        table_head("Description")
                    )
                )
            }
            table_body(
                for prop in rows {
                    table_row(
                        table_cell(
                            <div class="flex flex-col">
                                <code>(prop.name.as_str())</code>
                                if prop.label != prop.name {
                                    <span class="text-xs text-muted-foreground">(prop.label.as_str())</span>
                                }
                            </div>
                        )
                        table_cell((prop.type_label.as_str()))
                        if system {
                            table_cell(attrs: attributes! { colspan="2" }, "server-managed")
                        } else {
                            {
                                table_cell(if prop.required { "required" } else { "optional" })
                                table_cell(
                                    if let Some(default) = prop.default.as_deref() {
                                        <div>"default " <code>(default)</code></div>
                                    }
                                    for constraint in &prop.constraints {
                                        <div>(constraint.as_str())</div>
                                    }
                                    if !prop.enum_values.is_empty() {
                                        <div class="flex flex-wrap gap-1">
                                            for value in &prop.enum_values {
                                                <code>(value.as_str())</code>
                                            }
                                        </div>
                                    }
                                )
                            }
                        }
                        table_cell((prop.description.as_deref().unwrap_or("")))
                    )
                }
            )
        )
    })
}

#[component]
async fn page_heading(cx: &Cx, section: &str, title: &str) -> Result<impl View> {
    Ok(view! {
        <div class="flex flex-col gap-3">
            breadcrumb(
                breadcrumb_list(
                    breadcrumb_item(
                        breadcrumb_link(attrs: attributes! { href="/docs" }, "Docs")
                    )
                    breadcrumb_separator()
                    breadcrumb_item(breadcrumb_page((section)))
                    breadcrumb_separator()
                    breadcrumb_item(breadcrumb_page((title)))
                )
            )
            <h1 class="text-2xl font-semibold">(title)</h1>
        </div>
    })
}

#[component]
async fn nav_group(cx: &Cx, label: &str, items: &[NavItem]) -> Result<impl View> {
    Ok(view! {
        sidebar_group(
            sidebar_group_label((label))
            sidebar_group_content(
                sidebar_menu(
                    for item in items {
                        sidebar_menu_item(
                            sidebar_menu_button(
                                href: Some(item.href.as_str()),
                                active: item.active,
                                <span>(item.label.as_str())</span>
                            )
                        )
                    }
                )
            )
        )
    })
}

#[component]
async fn doc_link(cx: &Cx, item: &NavItem, v1: bool) -> Result<impl View> {
    let path_label = if v1 {
        format!("/v1/{}", item.name)
    } else {
        format!("/{}", item.name)
    };
    Ok(view! {
        <a href=(item.href.as_str()) class="block">
            card(
                card_header(<span class="font-medium">(item.label.as_str())</span>)
                card_content(<code class="text-xs text-muted-foreground">(path_label.as_str())</code>)
            )
        </a>
    })
}

#[component]
async fn toc_aside(cx: &Cx, items: &[TocItem]) -> Result<impl View> {
    Ok(view! {
        if !items.is_empty() {
            <aside class="hidden w-56 shrink-0 px-4 py-6 xl:block">
                <p class="text-xs font-medium text-muted-foreground">"On this page"</p>
                <ul class="mt-2 flex flex-col gap-1 text-sm">
                    for item in items {
                        if item.level > 1 {
                            <li class="pl-3">
                                <a href=(format!("#{}", item.anchor)) class="text-muted-foreground">(item.label.as_str())</a>
                            </li>
                        } else {
                            <li>
                                <a href=(format!("#{}", item.anchor)) class="text-muted-foreground">(item.label.as_str())</a>
                            </li>
                        }
                    }
                </ul>
            </aside>
        }
    })
}

fn current_key(path: &str) -> Option<String> {
    let rest = path.trim_start_matches("/docs").trim_matches('/');
    if rest.is_empty() { None } else { Some(rest.to_owned()) }
}

fn mark(items: Vec<NavItem>, current: Option<&str>) -> Vec<NavItem> {
    items
        .into_iter()
        .map(|mut item| {
            item.active = current == Some(item.name.as_str());
            item
        })
        .collect()
}

fn toc_for(loaded: &Loaded, path: &str) -> Vec<TocItem> {
    let Some(rest) = current_key(path) else {
        return build::landing_toc();
    };
    if let Some(slug) = rest.strip_prefix("auth/") {
        return build::auth_page(&loaded.spec, slug).map_or(Vec::new(), |doc| build::auth_toc(&doc));
    }
    if let Some(slug) = rest.strip_prefix("registry/") {
        return build::registry_page(&loaded.spec, slug).map_or(Vec::new(), |doc| build::registry_toc(&doc));
    }
    if rest == "mcp" {
        return build::mcp_page(&loaded.spec).map_or(Vec::new(), |doc| build::mcp_toc(&doc));
    }
    build::resource_doc(&loaded.spec, &loaded.resources, &loaded.fields, &rest)
        .map_or(Vec::new(), |doc| build::resource_toc(&doc))
}
