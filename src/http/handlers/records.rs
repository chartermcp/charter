//! The `/v1/{resource}` endpoints. The authorization middleware has already authenticated the
//! caller, checked the permission and validated the request, so each handler runs one record
//! action and describes its outcome.

use laravel::prelude::*;

use crate::actions::records;
use crate::models::User;
use crate::support::api::authorized::Authorized;
use crate::support::api::document;
use crate::support::ledger::{self, Source};
use crate::support::registry::Registry;
use crate::support::tokens::Principal;

pub async fn options_collection(Params(resource): Params<String>) -> laravel::Result<Response> {
    options_allow(&resource, false).await
}

pub async fn options_member(Params((resource, _id)): Params<(String, String)>) -> laravel::Result<Response> {
    options_allow(&resource, true).await
}

async fn options_allow(name: &str, member: bool) -> laravel::Result<Response> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource) = snapshot.enabled_resource(name) else {
        return Err(laravel::abort(404));
    };

    let allow = match (member, resource.read_only) {
        (false, true) => "GET, HEAD",
        (false, false) => "GET, HEAD, POST",
        (true, true) => "GET, HEAD",
        (true, false) => "DELETE, GET, HEAD, PATCH, PUT",
    };

    Ok((StatusCode::OK, "").into_response().with_header("allow", allow))
}

pub async fn index(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    let page = records::list(access).await?;

    Ok(document::respond(StatusCode::OK, &page))
}

pub async fn show(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;

    Ok(document::record(&access.resource, records::show(access).await?))
}

pub async fn store(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    attribute_api(&request).await?;
    let saved = records::create(access).await?;

    Ok(document::saved(&access.resource, saved, StatusCode::CREATED))
}

/// `PUT` replaces the attributes the caller may write; `PATCH` merges the ones sent.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    attribute_api(&request).await?;
    let saved = records::update(access).await?;

    Ok(document::saved(&access.resource, saved, StatusCode::OK))
}

pub async fn destroy(request: Request) -> laravel::Result<Response> {
    let access = Authorized::of(&request)?;
    attribute_api(&request).await?;

    if records::delete(access).await? {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Ok(document::not_found(&access.resource))
    }
}

/// Attribute this write to the API and, when present, the bearer user.
async fn attribute_api(request: &Request) -> laravel::Result<()> {
    ledger::source(Source::Api);

    // INTENTIONAL: anonymous /v1 writes have no Principal; authorize_resource stores one only for bearer callers.
    let Ok(principal) = Principal::of(request) else {
        return Ok(());
    };
    let user = User::query()
        .filter(User::id.eq(principal.user_id))
        .first_or_fail()
        .await?;

    ledger::acting_as(&user).await
}
