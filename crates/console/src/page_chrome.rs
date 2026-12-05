//! Shared page header for signed-in console pages.

use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{Child, View, component, view};

/// Title, muted subtitle, and an optional primary-action slot (children).
#[component]
pub(crate) async fn page_header(
    cx: &Cx,
    title: String,
    #[default] subtitle: Option<String>,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    Ok(view! {
        <header class="flex flex-wrap items-start justify-between gap-4">
            <div class="flex min-w-0 flex-col gap-1.5">
                <h1 class="text-[1.75rem] leading-8 font-semibold tracking-tight">(title)</h1>
                if let Some(subtitle) = subtitle {
                    <p class="max-w-2xl text-sm leading-6 text-muted-foreground">(subtitle)</p>
                }
            </div>
            (child)
        </header>
    })
}

/// The signed-in user is not an operator, so this screen stays blank.
#[component]
pub(crate) async fn unavailable(cx: &Cx, title: String) -> Result<impl View> {
    Ok(view! {
        page_header(
            title: title,
            subtitle: Some("This page isn't available.".to_owned()),
        )
    })
}

/// The host could not load the page.
#[component]
pub(crate) async fn notice(cx: &Cx, title: String, detail: String) -> Result<impl View> {
    Ok(view! {
        page_header(title: title)
        <p class="text-sm text-muted-foreground">(detail)</p>
    })
}
