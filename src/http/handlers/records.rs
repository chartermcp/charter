//! The `/v1/{resource}` endpoints. The authorization middleware has already authenticated the
//! caller, checked the permission and validated the request, so each handler runs one statement
//! and describes its outcome.

use laravel::prelude::*;

use crate::support::api::authorized::Authorized;
use crate::support::api::document;

pub async fn index(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, query) = access.list()?;
    let rows = statement.query()?.select().await?;

    document::collection(&access.resource, &rows, query)
}

pub async fn show(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let row = access.show()?.query()?.select_one().await?;

    document::record(&access.resource, row.as_ref())
}

pub async fn store(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, attributes) = access.insert()?;
    let row = statement.query()?.use_write_connection().select_one().await?;

    document::saved(&access.resource, attributes, row.as_ref(), StatusCode::CREATED)
}

/// `PUT` replaces the attributes the caller may write; `PATCH` merges the ones sent.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let (statement, attributes) = access.update()?;
    let row = statement.query()?.use_write_connection().select_one().await?;

    document::saved(&access.resource, attributes, row.as_ref(), StatusCode::OK)
}

pub async fn destroy(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let deleted = access.delete()?.query()?.update_returning().await?;

    match deleted {
        Some(_) => Ok(StatusCode::NO_CONTENT.into_response()),
        None => Ok(document::not_found(&access.resource)),
    }
}
