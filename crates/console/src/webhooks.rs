//! Registered webhooks. Signing secrets stay on the server.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::badge::{BadgeVariant, badge};
use crate::components::card::card;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::WebhookItem;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/webhooks")]
pub(crate) async fn webhooks_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.webhooks(headers(cx)).await) {
        Outcome::Ready(hooks) => Ok(view! { cx => render_webhooks(hooks: hooks) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => {
            Ok(view! { cx => unavailable(title: "Webhooks".to_owned()) }.boxed())
        }
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Webhooks".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_webhooks(hooks: Vec<WebhookItem>) -> Result<impl View> {
    let empty = hooks.is_empty();
    let count = count_label(hooks.len(), "webhook", "webhooks");
    Ok(view! {
        page_header(
            title: "Webhooks".to_owned(),
            subtitle: Some("Where events are sent. Signing secrets stay on the server.".to_owned()),
        )
        if empty {
            <p class="text-sm text-muted-foreground">"No webhooks yet."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Name")
                            table_head("URL")
                            table_head("Events")
                            table_head("Status")
                        )
                    )
                    table_body(
                        for hook in &hooks {
                            webhook_row(hook: hook)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn webhook_row(hook: &WebhookItem) -> Result<impl View> {
    let enabled = hook.enabled;
    Ok(view! {
        table_row(
            table_cell(
                <span class="font-medium">(hook.name.as_str())</span>
            )
            table_cell((hook.url.as_str()))
            table_cell((hook.event_pattern.as_str()))
            table_cell(
                if enabled {
                    badge(variant: BadgeVariant::Secondary, "enabled")
                } else {
                    badge(variant: BadgeVariant::Outline, "disabled")
                }
            )
        )
    })
}
