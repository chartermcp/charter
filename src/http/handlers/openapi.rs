//! `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog`.

use laravel::http::Method;
use laravel::prelude::*;
use serde_json::Value;

use crate::support::api::openapi;
use crate::support::registry::Registry;

const CATALOG_LINK: &str = "</.well-known/api-catalog>; rel=\"api-catalog\"";

pub async fn json() -> laravel::Result<Response> {
    Ok(Json(specification().await?).into_response())
}

pub async fn yaml() -> laravel::Result<Response> {
    let document = specification().await?;
    let body = serde_yml::to_string(&document).map_err(|error| laravel::Error::msg(error.to_string()))?;

    // Browsers download application/yaml; text/yaml displays inline...
    Ok((StatusCode::OK, body)
        .into_response()
        .with_header("content-type", "text/yaml; charset=utf-8"))
}

pub async fn catalog(request: Request) -> laravel::Result<Response> {
    let mut response = if request.method() == Method::HEAD {
        StatusCode::OK.into_response()
    } else {
        (StatusCode::OK, Json(openapi::catalog(&openapi::origin())))
            .into_response()
            .with_header("content-type", "application/linkset+json")
    };

    response = response.with_header("link", CATALOG_LINK);
    Ok(response)
}

async fn specification() -> laravel::Result<Value> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resources = snapshot
        .resources()
        .map(|resource| resource.as_ref())
        .collect::<Vec<_>>();

    Ok(openapi::document(&resources, &openapi::origin()))
}
