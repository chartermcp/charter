//! The signed-in overview.

use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::icon::icon;
use topcoat::icon::iconify::iconify_icon;
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{Child, View, ViewExt, component, view};

use crate::components::button::{ButtonSize, ButtonVariant, button_variants};
use crate::components::card::{card, card_description, card_footer, card_header, card_title};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;
use crate::ui::lift;

#[page("/console")]
pub(crate) async fn home_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = context(cx);
    let viewer = match state.host.viewer(headers(cx)).await {
        Ok(Some(viewer)) => viewer,
        Ok(None) => return Err(redirect("/console/sign-in").into()),
        Err(err) => return Err(lift(err)),
    };
    let operator = viewer.operator;
    Ok(view! { render_overview(operator: operator) }.boxed())
}

#[component]
async fn render_overview(cx: &Cx, operator: bool) -> Result<impl View> {
    Ok(view! {
        page_header(
            title: "Overview".to_owned(),
            subtitle: Some("Where to start, and the API reference.".to_owned()),
        )
        if operator {
            <section class="flex flex-col gap-3">
                <div class="flex flex-col gap-1">
                    <h2 class="text-base font-semibold">"Get started"</h2>
                    <p class="text-sm text-muted-foreground">"Three steps to a working API."</p>
                </div>
                <div class="grid gap-4 lg:grid-cols-3">
                    step_card(
                        step: "Step 1",
                        title: "Define a resource",
                        body: "Name an entity and add the fields it stores.",
                        href: "/console/registry/new",
                        action: "Create resource",
                        icon(data: iconify_icon!("lucide:pen"))
                    )
                    step_card(
                        step: "Step 2",
                        title: "Grant permissions",
                        body: "Choose which role can read or change a resource, and which fields.",
                        href: "/console/access/permissions",
                        action: "Configure access",
                        icon(data: iconify_icon!("lucide:shield"))
                    )
                    step_card(
                        step: "Step 3",
                        title: "Review records",
                        body: "Open a resource and look through the records it holds.",
                        href: "/console/resources",
                        action: "Open resources",
                        icon(data: iconify_icon!("lucide:rows-3"))
                    )
                </div>
            </section>
        } else {
            card(
                card_header(
                    card_title("Resources")
                    card_description("Records your role can read.")
                )
                card_footer(
                    <a
                        href="/console/resources"
                        class=(button_variants(ButtonVariant::Primary, ButtonSize::Md))
                    >
                        "Open resources"
                    </a>
                )
            )
        }
        <section class="overflow-hidden rounded-lg border border-border bg-card shadow-sm">
            <div class="flex flex-wrap items-baseline gap-x-6 gap-y-2 px-4 py-3 text-sm">
                <span class="w-28 text-muted-foreground">"Reference"</span>
                <a href="/openapi.json" class="underline-offset-4 hover:underline">"OpenAPI JSON"</a>
                <a href="/openapi.yaml" class="underline-offset-4 hover:underline">"OpenAPI YAML"</a>
            </div>
        </section>
    })
}

#[component]
async fn step_card(
    cx: &Cx,
    step: &'static str,
    title: &'static str,
    body: &'static str,
    href: &'static str,
    action: &'static str,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    Ok(view! {
        card(
            card_header(
                <div class="flex items-start justify-between gap-3">
                    <div class="flex min-w-0 flex-col gap-1.5">
                        <p class="text-xs text-muted-foreground">(step)</p>
                        card_title((title))
                        card_description((body))
                    </div>
                    <div
                        class="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary shadow-xs [&>svg]:size-4"
                        aria-hidden="true"
                    >
                        (child)
                    </div>
                </div>
            )
            card_footer(
                <a href=(href) class="text-sm font-medium underline-offset-4 hover:underline">
                    (action)
                </a>
            )
        )
    })
}
