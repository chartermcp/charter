use crate::assets::{
    APPLE_TOUCH, FAVICON_16, FAVICON_32, FAVICON_SVG, GEIST, GEIST_MONO, MARK_ON_DARK,
    MARK_ON_LIGHT, STYLES, WEB_MANIFEST,
};
use crate::meta::{NOT_FOUND, meta_for_path};
use crate::not_found::not_found_page;
use crate::site::{DOWNLOAD_HREF, absolute_url};
use topcoat::{
    Result,
    context::Cx,
    router::{Slot, error::NotFoundError, layout, request::uri},
    view::{View, class, component, error_boundary, view},
};

#[layout("/")]
pub async fn root_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let path = uri(cx).path().to_string();
    let known = meta_for_path(&path);
    let missing = known.is_none();
    let meta = known.unwrap_or(NOT_FOUND);
    let missing_path = path.clone();
    let bordered = path.starts_with("/docs") || path.starts_with("/changelog");
    let canonical = absolute_url(&path);
    let og_image = absolute_url("/og.png");
    let og_title = meta.title;
    let og_description = meta.description;

    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>(meta.title)</title>
                <meta name="description" content=(meta.description)>
                <meta name="theme-color" content="#0F0A16" media="(prefers-color-scheme: dark)">
                <meta name="theme-color" content="#F6F2F9" media="(prefers-color-scheme: light)">
                <meta name="theme-color" content="#0F0A16">
                if missing {
                    <meta name="robots" content="noindex">
                } else {
                    <link rel="canonical" href=(canonical.as_str())>
                }
                <meta property="og:type" content="website">
                <meta property="og:site_name" content="Charter">
                <meta property="og:title" content=(og_title)>
                <meta property="og:description" content=(og_description)>
                <meta property="og:url" content=(canonical.as_str())>
                <meta property="og:image" content=(og_image.as_str())>
                <meta name="twitter:card" content="summary_large_image">
                <meta name="twitter:title" content=(og_title)>
                <meta name="twitter:description" content=(og_description)>
                <meta name="twitter:image" content=(og_image.as_str())>
                <link rel="icon" href=(FAVICON_SVG) type="image/svg+xml">
                <link rel="icon" href=(FAVICON_32) type="image/png" sizes="32x32">
                <link rel="icon" href=(FAVICON_16) type="image/png" sizes="16x16">
                <link rel="apple-touch-icon" href=(APPLE_TOUCH) sizes="180x180">
                <link rel="manifest" href=(WEB_MANIFEST)>
                topcoat::font::link(font: GEIST)
                topcoat::font::link(font: GEIST_MONO)
                <link rel="stylesheet" href=(STYLES)>
                topcoat::dev::script()
            </head>
            <body>
                site_header(path: path.as_str(), bordered: bordered)
                error_boundary(
                    fallback: |error| {
                        if error.downcast_ref::<NotFoundError>().is_none() {
                            return Err(error);
                        }
                        Ok(view! { not_found_page(path: missing_path.as_str()) })
                    },
                    (slot)
                )
                site_footer()
            </body>
        </html>
    })
}

#[component]
async fn site_header(path: &str, bordered: bool) -> Result<impl View> {
    let docs_current = path.starts_with("/docs");
    let changelog_current = path.starts_with("/changelog");
    Ok(view! {
        <header class=(class!("site-header", "bordered" if bordered))>
            <div class="wrap">
                <a href="/" class="brand" aria-label="Charter home">
                    brand_mark(size: 44)
                    <span class="wordmark">"Charter"</span>
                </a>
                <nav class="nav" aria-label="Main">
                    <a
                        href="/docs/"
                        if docs_current { aria-current="page" }
                    >"Docs"</a>
                    <a
                        href="/changelog/"
                        if changelog_current { aria-current="page" }
                    >"Changelog"</a>
                    <a href=(DOWNLOAD_HREF) class="btn btn-sm btn-primary">"Download"</a>
                </nav>
            </div>
        </header>
    })
}

/// Mark that follows system light/dark via `<picture>` (on-light / on-dark SVGs).
#[component]
async fn brand_mark(size: u32) -> Result<impl View> {
    let size_str = size.to_string();
    Ok(view! {
        <picture>
            <source media="(prefers-color-scheme: light)" srcset=(MARK_ON_LIGHT)>
            <img
                class="brand-mark"
                src=(MARK_ON_DARK)
                width=(size_str.as_str())
                height=(size_str.as_str())
                alt=""
                aria-hidden="true"
            >
        </picture>
    })
}

#[component]
async fn site_footer() -> Result<impl View> {
    Ok(view! {
        <footer class="site-footer">
            <div class="wrap">
                <span class="copy">
                    brand_mark(size: 20)
                    "© 2026 Snaapi LLC"
                </span>
                <nav aria-label="Footer">
                    <a href="/docs/">"Docs"</a>
                    <a href="/changelog/">"Changelog"</a>
                    <a href=(DOWNLOAD_HREF)>"Download"</a>
                </nav>
            </div>
        </footer>
    })
}
