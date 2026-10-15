//! The resource index. Opening one resource shows its records.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::badge::{BadgeVariant, badge};
use crate::components::button::{ButtonSize, ButtonVariant, button_variants};
use crate::components::card::card;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::{ConsoleError, ResourceSummary};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;
use crate::ui::lift;

struct CatalogRow {
    href: String,
    edit_href: String,
    new_href: String,
    name: String,
    description: String,
    actions: Vec<String>,
    can_create: bool,
    enabled: bool,
}

#[page("/console/resources")]
pub(crate) async fn resources_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let viewer = match state.host.viewer(headers(cx)).await {
        Ok(Some(viewer)) => viewer,
        Ok(None) | Err(ConsoleError::Unauthenticated) => {
            return Err(redirect("/console/sign-in").into());
        }
        Err(err) => return Err(lift(err)),
    };
    let resources = match state.host.resources(headers(cx)).await {
        Ok(resources) => resources,
        Err(ConsoleError::Unauthenticated) => return Err(redirect("/console/sign-in").into()),
        Err(err) => return Err(lift(err)),
    };
    let operator = viewer.operator;
    let rows: Vec<CatalogRow> = resources.into_iter().map(catalog_row).collect();
    let empty = rows.is_empty();
    let count = if rows.len() == 1 {
        "1 resource".to_owned()
    } else {
        format!("{} resources", rows.len())
    };
    Ok(
        view! { render_catalog(rows: rows, operator: operator, empty: empty, count: count) }
            .boxed(),
    )
}

fn catalog_row(resource: ResourceSummary) -> CatalogRow {
    let name = resource.name;
    CatalogRow {
        href: format!("/console/resources/{name}"),
        edit_href: format!("/console/registry/{name}"),
        new_href: format!("/console/resources/{name}/new"),
        description: resource
            .description
            .unwrap_or_else(|| "No description".to_owned()),
        actions: resource.actions,
        can_create: resource.can_create,
        enabled: resource.enabled,
        name,
    }
}

#[component]
async fn render_catalog(
    rows: Vec<CatalogRow>,
    operator: bool,
    empty: bool,
    count: String,
) -> Result<impl View> {
    let new_href = "/console/registry/new";
    Ok(view! {
        page_header(
            title: "Resources".to_owned(),
            subtitle: Some("Open a resource to review its records.".to_owned()),
            if operator {
                <a
                    href=(new_href)
                    class=(button_variants(ButtonVariant::Primary, ButtonSize::Md))
                >
                    "New resource"
                </a>
            }
        )
        if empty {
            <p class="text-sm text-muted-foreground">
                if operator {
                    "No resources yet."
                } else {
                    "No resources are visible to your role yet."
                }
            </p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count.as_str())</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Resource")
                            table_head("Access")
                            table_head("")
                        )
                    )
                    table_body(
                        for item in &rows {
                            catalog_row_view(item: item, operator: operator)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn catalog_row_view(item: &CatalogRow, operator: bool) -> Result<impl View> {
    let no_access = item.actions.is_empty();
    Ok(view! {
        table_row(
            table_cell(
                <div class="flex flex-col gap-0.5">
                    <a href=(item.href.as_str()) class="font-medium underline-offset-4 hover:underline">
                        (item.name.as_str())
                    </a>
                    <span class="text-xs text-muted-foreground">(item.description.as_str())</span>
                </div>
            )
            table_cell(
                <div class="flex flex-wrap gap-1.5">
                    if !item.enabled {
                        badge(variant: BadgeVariant::Outline, "disabled")
                    }
                    if no_access {
                        <span class="text-sm text-muted-foreground">"No access"</span>
                    }
                    for action in &item.actions {
                        badge(variant: BadgeVariant::Secondary, (action.as_str()))
                    }
                </div>
            )
            table_cell(
                <div class="flex justify-end gap-3 text-sm text-muted-foreground">
                    <a href=(item.href.as_str()) class="hover:text-foreground">"View"</a>
                    if item.can_create {
                        <a href=(item.new_href.as_str()) class="hover:text-foreground">"Create"</a>
                    }
                    if operator {
                        <a href=(item.edit_href.as_str()) class="hover:text-foreground">"Edit"</a>
                    }
                </div>
            )
        )
    })
}
