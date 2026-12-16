//! `/docs`, `/docs/errors`, `/docs/{section}`, and `/docs/{resource}/{action}`.

use laravel::inertia::{self, Page};
use laravel::prelude::*;

use crate::support::api::docs as view;

pub async fn index() -> laravel::Result<Page> {
    Ok(inertia::render("docs/Index", view::index().await?))
}

pub async fn errors() -> laravel::Result<Page> {
    Ok(inertia::render("docs/Errors", view::errors().await?))
}

pub async fn show(Params(name): Params<String>) -> laravel::Result<Page> {
    if let Some(page) = view::section(&name).await? {
        return Ok(inertia::render("docs/Section", page));
    }

    let Some(page) = view::show(&name).await? else {
        return Err(laravel::abort(404));
    };

    Ok(inertia::render("docs/Show", page))
}

pub async fn action(Params((name, action)): Params<(String, String)>) -> laravel::Result<Page> {
    if let Some(page) = view::section_action(&name, &action).await? {
        return Ok(inertia::render("docs/Action", page));
    }

    let Some(page) = view::resource_action(&name, &action).await? else {
        return Err(laravel::abort(404));
    };

    Ok(inertia::render("docs/Action", page))
}
