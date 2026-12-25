//! JSON:API documents for successful responses.

use laravel::db::Row;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use serde_json::{Map, Value, json};

use super::error::ApiError;
use super::query::ListQuery;
use crate::support::registry::ResourceDef;
use crate::support::sensitive;

pub fn respond(status: StatusCode, document: &Value) -> Response {
    (status, Json(document.clone()))
        .into_response()
        .with_header("content-type", "application/vnd.api+json")
}

/// A resource object, or `None` when the row is absent (an empty page, or nothing written).
pub fn object(resource: &ResourceDef, row: &Row, reveal: bool) -> laravel::Result<Option<Value>> {
    let Some(id) = row.try_get::<Option<Uuid>>("id")? else {
        return Ok(None);
    };

    let mut attributes = match row.try_get::<Value>("attrs")? {
        Value::Object(attributes) => attributes,
        _ => Map::new(),
    };
    sensitive::present(resource, &mut attributes, reveal)?;

    for column in ["created_at", "updated_at"] {
        let at = row.try_get::<Timestamp>(column)?;
        attributes.insert(column.to_string(), json!(at.format("%Y-%m-%dT%H:%M:%SZ")));
    }

    Ok(Some(
        json!({ "type": resource.name, "id": id, "attributes": attributes }),
    ))
}

/// The page of a list, with its paging meta.
pub fn page(resource: &ResourceDef, rows: &[Row], query: &ListQuery, reveal: bool) -> laravel::Result<Value> {
    let total = rows
        .first()
        .map(|row| row.try_get::<i64>("total"))
        .transpose()?
        .unwrap_or(0);

    let data = rows
        .iter()
        .map(|row| object(resource, row, reveal))
        .collect::<laravel::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    let pages = (total + query.limit - 1) / query.limit;

    Ok(json!({
        "data": data,
        "meta": {
            "limit": query.limit,
            "offset": query.offset,
            "total": total,
            "pages": pages,
            "currentPage": query.offset / query.limit + 1,
        },
    }))
}

pub fn collection(resource: &ResourceDef, rows: &[Row], query: &ListQuery, reveal: bool) -> laravel::Result<Response> {
    Ok(respond(StatusCode::OK, &page(resource, rows, query, reveal)?))
}

/// The `/v1` collection root: enabled resources the caller may read.
pub fn index(resources: &[&ResourceDef]) -> Response {
    let data = resources
        .iter()
        .map(|resource| {
            json!({
                "type": "resources",
                "id": resource.name,
                "attributes": { "name": resource.name },
                "links": { "related": format!("/v1/{}", resource.name) },
            })
        })
        .collect::<Vec<_>>();

    respond(
        StatusCode::OK,
        &json!({
            "data": data,
            "links": { "self": "/v1" },
        }),
    )
}

/// The document of a single record, or `None` when no row matched the id and the caller's row filters.
pub fn found(resource: &ResourceDef, row: Option<&Row>, reveal: bool) -> laravel::Result<Option<Value>> {
    let data = row.map(|row| object(resource, row, reveal)).transpose()?.flatten();

    Ok(data.map(|data| json!({ "data": data })))
}

/// A single record, or `404` when no row matched the id and the caller's row filters.
pub fn record(resource: &ResourceDef, row: Option<&Row>, reveal: bool) -> laravel::Result<Response> {
    match found(resource, row, reveal)? {
        Some(document) => Ok(respond(StatusCode::OK, &document)),
        None => Ok(not_found(resource)),
    }
}

/// The outcome row of an insert or update: the document of the saved record, or a not found
/// error when the target was not visible, or a conflict when a unique field already holds the value.
pub fn saved_record(
    resource: &ResourceDef,
    attributes: &Map<String, Value>,
    row: Option<&Row>,
    reveal: bool,
) -> laravel::Result<Result<Value, ApiError>> {
    let row = row.ok_or_else(|| laravel::Error::msg("a write returned no outcome"))?;

    if row.try_get::<i64>("found")? == 0 {
        return Ok(Err(missing(resource)));
    }

    if row.try_get::<i64>("conflicts")? > 0 {
        return Ok(Err(conflict(resource, attributes)));
    }

    let data = object(resource, row, reveal)?.ok_or_else(|| laravel::Error::msg("a write saved no row"))?;

    Ok(Ok(json!({ "data": data })))
}

/// The saved record of an insert or update, `404` when the target was not visible, or `409` when
/// a unique field already holds the value.
pub fn saved(
    resource: &ResourceDef,
    attributes: &Map<String, Value>,
    row: Option<&Row>,
    status: StatusCode,
    reveal: bool,
) -> laravel::Result<Response> {
    let document = match saved_record(resource, attributes, row, reveal)? {
        Ok(document) => document,
        Err(error) => return Ok(error.into_response()),
    };
    let mut response = respond(status, &document);

    if status == StatusCode::CREATED {
        let id = document["data"]["id"].as_str().unwrap_or_default();
        response = response.with_header("location", format!("/v1/{}/{id}", resource.name));
    }

    Ok(response)
}

pub fn not_found(resource: &ResourceDef) -> Response {
    missing(resource).into_response()
}

pub fn missing(resource: &ResourceDef) -> ApiError {
    ApiError::not_found(format!("No {} record matched that id", resource.name))
}

fn conflict(resource: &ResourceDef, attributes: &Map<String, Value>) -> ApiError {
    let fields = resource
        .fields
        .iter()
        .filter(|field| field.unique && attributes.get(&field.name).is_some_and(|value| !value.is_null()))
        .map(|field| format!("`{}`", field.name))
        .collect::<Vec<_>>()
        .join(", ");

    ApiError::conflict(format!(
        "{} {} record already holds that value for unique field(s) {fields}",
        indefinite_article(&resource.name),
        resource.name
    ))
}

fn indefinite_article(name: &str) -> &'static str {
    match name.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u' | 'A' | 'E' | 'I' | 'O' | 'U') => "an",
        _ => "a",
    }
}
