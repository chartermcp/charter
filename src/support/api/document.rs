//! JSON:API documents for successful responses.

use laravel::db::Row;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use serde_json::{Map, Value, json};

use super::error::ApiError;
use super::query::ListQuery;
use crate::support::registry::ResourceDef;

pub fn respond(status: StatusCode, document: &Value) -> Response {
    (status, Json(document.clone()))
        .into_response()
        .with_header("content-type", "application/vnd.api+json")
}

/// A resource object, or `None` when the row is absent (an empty page, or nothing written).
pub fn object(resource: &ResourceDef, row: &Row) -> laravel::Result<Option<Value>> {
    let Some(id) = row.try_get::<Option<Uuid>>("id")? else {
        return Ok(None);
    };

    let mut attributes = match row.try_get::<Value>("attrs")? {
        Value::Object(attributes) => attributes,
        _ => Map::new(),
    };

    for column in ["created_at", "updated_at"] {
        let at = row.try_get::<Timestamp>(column)?;
        attributes.insert(column.to_string(), json!(at.format("%Y-%m-%dT%H:%M:%SZ")));
    }

    Ok(Some(
        json!({ "type": resource.name, "id": id, "attributes": attributes }),
    ))
}

fn list_document(resource: &ResourceDef, rows: &[Row], query: &ListQuery) -> laravel::Result<Value> {
    let total = rows
        .first()
        .map(|row| row.try_get::<i64>("total"))
        .transpose()?
        .unwrap_or(0);

    let data = rows
        .iter()
        .map(|row| object(resource, row))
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

/// The page of a list, with its paging meta.
pub fn collection(resource: &ResourceDef, rows: &[Row], query: &ListQuery) -> laravel::Result<Response> {
    Ok(respond(StatusCode::OK, &list_document(resource, rows, query)?))
}

/// A single record, or `404` when no row matched the id and the caller's row filters.
pub fn record(resource: &ResourceDef, row: Option<&Row>) -> laravel::Result<Response> {
    match row.map(|row| object(resource, row)).transpose()?.flatten() {
        Some(data) => Ok(respond(StatusCode::OK, &json!({ "data": data }))),
        None => Ok(not_found(resource)),
    }
}

/// The outcome row of an insert or update: the saved record, `404` when the target was not
/// visible, or `409` when a unique field already holds the value.
pub fn saved(
    resource: &ResourceDef,
    attributes: &Map<String, Value>,
    row: Option<&Row>,
    status: StatusCode,
) -> laravel::Result<Response> {
    let row = row.ok_or_else(|| laravel::Error::msg("a write returned no outcome"))?;

    if row.try_get::<i64>("found")? == 0 {
        return Ok(not_found(resource));
    }

    if row.try_get::<i64>("conflicts")? > 0 {
        return Ok(conflict(resource, attributes));
    }

    let data = object(resource, row)?.ok_or_else(|| laravel::Error::msg("a write saved no row"))?;
    let mut response = respond(status, &json!({ "data": data }));

    if status == StatusCode::CREATED {
        let location = format!("/v1/{}/{}", resource.name, data["id"].as_str().unwrap_or_default());
        response = response.with_header("location", location);
    }

    Ok(response)
}

pub fn not_found(resource: &ResourceDef) -> Response {
    ApiError::not_found(format!("No {} record matched that id", resource.name)).into_response()
}

fn conflict(resource: &ResourceDef, attributes: &Map<String, Value>) -> Response {
    let fields = resource
        .fields
        .iter()
        .filter(|field| field.unique && attributes.get(&field.name).is_some_and(|value| !value.is_null()))
        .map(|field| format!("`{}`", field.name))
        .collect::<Vec<_>>()
        .join(", ");

    ApiError::conflict(format!(
        "a {} record already holds that value for unique field(s) {fields}",
        resource.name
    ))
    .into_response()
}
