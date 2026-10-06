//! MCP tools and how this process serves them.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::card::card;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::{McpPage, McpTool};
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/mcp")]
pub(crate) async fn mcp_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.mcp(headers(cx)).await) {
        Outcome::Ready(page) => Ok(view! { cx => render_mcp(page: page) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => Ok(view! { cx => unavailable(title: "MCP".to_owned()) }.boxed()),
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "MCP".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_mcp(page: McpPage) -> Result<impl View> {
    let server = if page.enabled { "On" } else { "Off" };
    let protocol = if page.strict {
        "2026-07-28 only"
    } else {
        "Current and older versions"
    };
    let role = page.role.unwrap_or_else(|| "Not set".to_owned());
    let tools = page.tools;
    let empty = tools.is_empty();
    let count = count_label(tools.len(), "tool", "tools");
    Ok(view! {
        page_header(
            title: "MCP".to_owned(),
            subtitle: Some(
                "Tools this binary serves at /mcp when the MCP server is mounted. An operator session is required."
                    .to_owned(),
            ),
        )
        <section class="overflow-hidden rounded-lg border border-border">
            fact(label: "Path", value: "/mcp".to_owned())
            fact(label: "Server", value: server.to_owned())
            fact(label: "Protocol", value: protocol.to_owned())
            fact(label: "Data role", value: role)
        </section>
        if empty {
            <p class="text-sm text-muted-foreground">"No tools are registered."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Group")
                            table_head("Tool")
                        )
                    )
                    table_body(
                        for tool in &tools {
                            tool_row(tool: tool)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn fact(label: &'static str, value: String) -> Result<impl View> {
    Ok(view! {
        <div class="flex flex-wrap items-baseline gap-x-6 gap-y-2 border-b border-border px-4 py-3 text-sm last:border-b-0">
            <span class="w-28 text-muted-foreground">(label)</span>
            <span>(value)</span>
        </div>
    })
}

#[component]
async fn tool_row(tool: &McpTool) -> Result<impl View> {
    Ok(view! {
        table_row(
            table_cell((tool.group.as_str()))
            table_cell(
                <span class="font-medium">(tool.name.as_str())</span>
            )
        )
    })
}
