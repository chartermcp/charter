//! `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog`.

use laravel::http::Method;
use laravel::prelude::*;
use serde_json::Value;

use crate::support::api::openapi;
use crate::support::docs_cache;
use crate::support::registry::Registry;

const CATALOG_LINK: &str = "</.well-known/api-catalog>; rel=\"api-catalog\"";

pub async fn json() -> laravel::Result<Response> {
    let document = docs_cache::remember("openapi.json", specification()).await?;

    Ok(crate::http::handlers::llms::with_described_by(
        Json(document).into_response(),
    ))
}

pub async fn yaml() -> laravel::Result<Response> {
    let body = docs_cache::remember("openapi.yaml", async {
        let document = specification().await?;
        Ok(serde_yml::to_string(&document)?)
    })
    .await?;

    // Browsers download application/yaml; text/yaml displays inline...
    Ok(crate::http::handlers::llms::with_described_by(
        (StatusCode::OK, body)
            .into_response()
            .with_header("content-type", "text/yaml; charset=utf-8"),
    ))
}

pub async fn catalog(request: Request) -> laravel::Result<Response> {
    let mut response = if request.method() == Method::HEAD {
        StatusCode::OK.into_response()
    } else {
        (StatusCode::OK, Json(openapi::catalog(&openapi::origin())))
            .into_response()
            .with_header("content-type", "application/linkset+json")
    };

    response = response.with_header("link", catalog_link());
    Ok(response)
}

fn catalog_link() -> String {
    match crate::support::api::llms::described_by() {
        Some(described) => format!("{CATALOG_LINK}, {described}"),
        None => CATALOG_LINK.to_string(),
    }
}

async fn specification() -> laravel::Result<Value> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resources = snapshot
        .resources()
        .map(|resource| resource.as_ref())
        .collect::<Vec<_>>();

    Ok(openapi::document(&resources, &openapi::origin()))
}
