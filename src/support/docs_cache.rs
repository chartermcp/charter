//! TTL cache for generated public docs, OpenAPI, and llms.txt.
//!
//! These responses are built from the registry and the request origin. Holding them for
//! `CHARTER_DOCS_CACHE_TTL` keeps `/llms.txt`, Markdown twins, and the OpenAPI documents from
//! being rendered on every request. A TTL of `0` disables the cache. Registry edits bump a
//! generation counter so the next request rebuilds.

use std::future::Future;

use laravel::cache;
use laravel::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::charter::Charter;
use crate::support::api::openapi;

const GENERATION_KEY: &str = "charter:docs:generation";

/// Return a cached generated document, or build and store it for the configured TTL.
pub async fn remember<T, F>(document: &str, generate: F) -> laravel::Result<T>
where
    T: Serialize + DeserializeOwned,
    F: Future<Output = laravel::Result<T>>,
{
    let Some(ttl) = ttl() else {
        return generate.await;
    };

    let key = key(document).await?;
    if let Some(value) = cache::get::<T>(&key).await? {
        return Ok(value);
    }

    let value = Box::pin(generate).await?;
    cache::put(&key, &value, ttl.seconds()).await?;
    Ok(value)
}

/// Cache a generated document when it exists. Missing pages stay uncached.
pub async fn remember_optional<F>(document: &str, generate: F) -> laravel::Result<Option<String>>
where
    F: Future<Output = laravel::Result<Option<String>>>,
{
    let Some(ttl) = ttl() else {
        return generate.await;
    };

    let key = key(document).await?;
    if let Some(body) = cache::get::<String>(&key).await? {
        return Ok(Some(body));
    }

    let Some(body) = Box::pin(generate).await? else {
        return Ok(None);
    };

    cache::put(&key, &body, ttl.seconds()).await?;
    Ok(Some(body))
}

/// `Cache-Control` for a generated public document, when caching is on.
#[must_use]
pub fn cache_control() -> Option<String> {
    ttl().map(|ttl| format!("public, max-age={ttl}"))
}

/// Drop cached documents after a registry change so the next request rebuilds them.
pub async fn bump() -> laravel::Result<()> {
    if ttl().is_none() {
        return Ok(());
    }

    cache::increment_or_add(GENERATION_KEY, 1, 30.days()).await?;
    Ok(())
}

fn ttl() -> Option<i64> {
    let ttl = laravel::config().section::<Charter>().docs_cache_ttl;
    (ttl > 0).then_some(ttl)
}

async fn key(document: &str) -> laravel::Result<String> {
    let generation = cache::get::<i64>(GENERATION_KEY).await?.unwrap_or(0);
    Ok(format!("charter:docs:{generation}:{}:{document}", openapi::origin()))
}
