//! `/llms.txt`, `/llms-full.txt`, and Markdown twins of the docs pages.

use laravel::prelude::*;

use crate::config::charter::Charter;
use crate::support::api::llms;
use crate::support::docs_cache;

pub async fn index() -> laravel::Result<Response> {
    let path = charter().llms_path().map(str::to_owned);
    Box::pin(serve("llms.txt", path.as_deref(), llms::index)).await
}

pub async fn full() -> laravel::Result<Response> {
    let path = charter().llms_full_path().map(str::to_owned);
    Box::pin(serve("llms-full.txt", path.as_deref(), llms::full)).await
}

pub async fn markdown_index() -> laravel::Result<Response> {
    markdown_response(
        docs_cache::remember("docs.md", llms::markdown_index()).await?,
        "/docs/index.md",
    )
}

pub async fn markdown_errors() -> laravel::Result<Response> {
    markdown_response(
        docs_cache::remember("docs/errors.md", llms::markdown_errors()).await?,
        "/docs/errors.md",
    )
}

pub async fn markdown_show(Params(name): Params<String>) -> laravel::Result<Response> {
    let Some(name) = markdown_stem(&name) else {
        return Ok(markdown_not_found(&format!("/docs/{name}")));
    };
    let Some(body) = docs_cache::remember_optional(&format!("docs/{name}.md"), llms::markdown_show(name)).await? else {
        return Ok(markdown_not_found(&format!("/docs/{name}.md")));
    };

    markdown_response(body, &format!("/docs/{name}.md"))
}

pub async fn markdown_action(Params((name, action)): Params<(String, String)>) -> laravel::Result<Response> {
    let Some(action) = markdown_stem(&action) else {
        return Ok(markdown_not_found(&format!("/docs/{name}/{action}")));
    };
    let Some(body) = docs_cache::remember_optional(
        &format!("docs/{name}/{action}.md"),
        llms::markdown_action(&name, action),
    )
    .await?
    else {
        return Ok(markdown_not_found(&format!("/docs/{name}/{action}.md")));
    };

    markdown_response(body, &format!("/docs/{name}/{action}.md"))
}

pub(crate) fn markdown_stem(value: &str) -> Option<&str> {
    value.strip_suffix(".md").filter(|stem| !stem.is_empty())
}

pub(crate) fn markdown_not_found(markdown_href: &str) -> Response {
    let href = if markdown_href.ends_with(".md") {
        markdown_href.to_string()
    } else {
        format!("{markdown_href}.md")
    };
    let mut response = (
        StatusCode::NOT_FOUND,
        "# Not found\n\nNo documentation page matched this URL.\n",
    )
        .into_response()
        .with_header("content-type", "text/markdown; charset=utf-8")
        .with_header("content-disposition", "inline");
    if let Some(links) = llms::page_links(&href) {
        response = response.with_header("link", links);
    } else if let Some(link) = llms::described_by() {
        response = response.with_header("link", link);
    }
    with_cache_control(response)
}

pub(crate) fn markdown_response(body: String, markdown_href: &str) -> laravel::Result<Response> {
    let mut response = (StatusCode::OK, body)
        .into_response()
        .with_header("content-type", "text/markdown; charset=utf-8")
        .with_header("content-disposition", "inline");
    if let Some(links) = llms::page_links(markdown_href) {
        response = response.with_header("link", links);
    }
    Ok(with_cache_control(response))
}

pub(crate) fn with_described_by(response: Response) -> Response {
    let response = match llms::described_by() {
        Some(link) => response.with_header("link", link),
        None => response,
    };
    with_cache_control(response)
}

pub(crate) fn with_cache_control(response: Response) -> Response {
    match docs_cache::cache_control() {
        Some(value) => response.with_header("cache-control", value),
        None => response,
    }
}

async fn serve(
    document: &str,
    path: Option<&str>,
    generate: impl AsyncFnOnce() -> laravel::Result<String>,
) -> laravel::Result<Response> {
    let body = match path {
        Some(path) => read_override(path).await?,
        None => docs_cache::remember(document, generate()).await?,
    };

    let mut response = (StatusCode::OK, body)
        .into_response()
        .with_header("content-type", "text/markdown; charset=utf-8")
        .with_header("content-disposition", "inline");
    if let Some(link) = llms::described_by() {
        response = response.with_header("link", link);
    }
    Ok(with_cache_control(response))
}

async fn read_override(path: &str) -> laravel::Result<String> {
    tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read llms override `{path}`"))
}

fn charter() -> Charter {
    laravel::config().section::<Charter>().clone()
}
