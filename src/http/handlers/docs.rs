//! `/docs`, `/docs/errors`, `/docs/{section}`, and `/docs/{resource}/{action}`.

use laravel::head::{self, Head, Link};
use laravel::inertia::{self, Page};
use laravel::prelude::*;

use super::llms::{markdown_response, markdown_stem};
use crate::config::charter::Charter;
use crate::support::api::docs as view;
use crate::support::api::llms;
use crate::support::docs_cache;

pub async fn index() -> laravel::Result<Response> {
    html_page(inertia::render("docs/Index", view::index().await?), "/docs/index.md")
}

pub async fn errors() -> laravel::Result<Response> {
    html_page(inertia::render("docs/Errors", view::errors().await?), "/docs/errors.md")
}

pub async fn show(Params(name): Params<String>) -> laravel::Result<Response> {
    if let Some(stem) = markdown_stem(&name) {
        return markdown_show(stem).await;
    }

    if let Some(page) = view::section(&name).await? {
        return html_page(inertia::render("docs/Section", page), &format!("/docs/{name}.md"));
    }

    let Some(page) = view::show(&name).await? else {
        return Err(laravel::abort(404));
    };

    html_page(inertia::render("docs/Show", page), &format!("/docs/{name}.md"))
}

pub async fn action(Params((name, action)): Params<(String, String)>) -> laravel::Result<Response> {
    if let Some(stem) = markdown_stem(&action) {
        return markdown_action(&name, stem).await;
    }

    if let Some(page) = view::section_action(&name, &action).await? {
        return html_page(
            inertia::render("docs/Action", page),
            &format!("/docs/{name}/{action}.md"),
        );
    }

    let Some(page) = view::resource_action(&name, &action).await? else {
        return Err(laravel::abort(404));
    };

    html_page(
        inertia::render("docs/Action", page),
        &format!("/docs/{name}/{action}.md"),
    )
}

async fn markdown_show(name: &str) -> laravel::Result<Response> {
    if charter().disable_llms {
        return Ok(crate::http::handlers::llms::markdown_not_found(&format!(
            "/docs/{name}.md"
        )));
    }

    let Some(body) = docs_cache::remember_optional(&format!("docs/{name}.md"), llms::markdown_show(name)).await? else {
        return Ok(crate::http::handlers::llms::markdown_not_found(&format!(
            "/docs/{name}.md"
        )));
    };

    markdown_response(body, &format!("/docs/{name}.md"))
}

async fn markdown_action(name: &str, action: &str) -> laravel::Result<Response> {
    if charter().disable_llms {
        return Ok(crate::http::handlers::llms::markdown_not_found(&format!(
            "/docs/{name}/{action}.md"
        )));
    }

    let Some(body) =
        docs_cache::remember_optional(&format!("docs/{name}/{action}.md"), llms::markdown_action(name, action)).await?
    else {
        return Ok(crate::http::handlers::llms::markdown_not_found(&format!(
            "/docs/{name}/{action}.md"
        )));
    };

    markdown_response(body, &format!("/docs/{name}/{action}.md"))
}

fn html_page(page: Page, markdown_href: &str) -> laravel::Result<Response> {
    if !charter().disable_llms {
        head::merge(
            Head::new()
                .link(Link::new("describedby", "/llms.txt").attr("type", "text/markdown"))
                .link(Link::new("alternate", markdown_href).attr("type", "text/markdown")),
        );
    }

    let mut response = page.into_response();
    if let Some(links) = llms::page_links(markdown_href) {
        response = response.with_header("link", links);
    }
    Ok(response)
}

fn charter() -> Charter {
    laravel::config().section::<Charter>().clone()
}
