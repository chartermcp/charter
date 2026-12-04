//! Site-wide 404: a catch-all route plus the page the root layout shows for it.

use crate::site::INSTALL_HREF;
use topcoat::{
    Result,
    context::Cx,
    router::{StatusCode, not_found},
    view::{View, component, view},
};

// Unmatched URLs otherwise 404 before any layout runs; this route sends them
// through the root layout so they get the site header and footer.
not_found!("/");

/// Body for any request that ends in a not-found error.
#[component]
pub async fn not_found_page(cx: &Cx, path: &str) -> Result<impl View> {
    Ok(view! {
        (StatusCode::NOT_FOUND)
        <main>
            <div class="wrap not-found-page">
                <span class="not-found-code">"404"</span>
                <h1>"Page not found"</h1>
                <p>"Nothing lives at "<code>(path)</code>". The link may be out of date, or the page may have moved."</p>
                <nav class="not-found-links" aria-label="Suggested pages">
                    <a href="/" class="btn btn-primary">"Home"</a>
                    <a href="/docs/" class="btn btn-ghost">"Documentation"</a>
                    <a href=(INSTALL_HREF) class="btn btn-ghost">"Install"</a>
                </nav>
            </div>
        </main>
    })
}
