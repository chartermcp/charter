use std::collections::HashMap;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::{Document, ErrorDocument};

use crate::AppState;
use crate::context::ResourceContext;
use crate::handlers::list_query;

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection, honoring the documented `?_limit / _offset / _sort / fields /
/// field__op=value` grammar and projecting attributes to the role-allowed
/// fields (and, if the request narrows it further via `?fields=`, to that
/// intersection).
pub(crate) async fn index(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let resource_name = ctx.resource.name.as_str();
    let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());

    match state
        .client
        .list_filtered(resource_name, &opts.to_db())
        .await
    {
        Ok(rows) => {
            let data: Vec<Value> = rows
                .into_iter()
                .map(|r| to_resource_object(resource_name, r, &attribute_fields))
                .collect();
            Document::new(data).into_response()
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "list failed");
            ErrorDocument::single(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal Server Error",
                "failed to list records",
            )
            .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// `GET /v1/{resource}/{id}` — fetch a single record as a JSON:API resource,
/// projected to the caller-allowed fields.
pub(crate) async fn show(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Path((_, id)): Path<(String, Uuid)>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();
    match state.client.get(resource_name, id).await {
        Ok(Some(row)) => {
            let data = to_resource_object(resource_name, row, &ctx.allowed_fields);
            Document::new(data).into_response()
        }
        Ok(None) => ErrorDocument::single(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Not Found",
            "record not found",
        )
        .into_response_with(StatusCode::NOT_FOUND),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, id = %id, "get failed");
            ErrorDocument::single(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal Server Error",
                "failed to get record",
            )
            .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Narrow `allowed_fields` to those explicitly requested via `?fields=...`,
/// preserving the order from the registry (not the request). When no
/// `fields` param was given, the full allowed set is returned.
fn select_attribute_fields(allowed: &[FieldRow], requested: Option<&[String]>) -> Vec<FieldRow> {
    let Some(requested) = requested else {
        return allowed.to_vec();
    };
    let want: std::collections::HashSet<&str> = requested.iter().map(String::as_str).collect();
    allowed
        .iter()
        .filter(|f| want.contains(f.name.as_str()))
        .cloned()
        .collect()
}

fn to_resource_object(resource: &str, record: Record, attribute_fields: &[FieldRow]) -> Value {
    let source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut attributes = Map::new();
    for field in attribute_fields {
        if let Some(v) = source.get(&field.name) {
            attributes.insert(field.name.clone(), v.clone());
        }
    }
    attributes.insert("created_at".into(), json!(record.created_at));
    attributes.insert("updated_at".into(), json!(record.updated_at));
    json!({
        "type": resource,
        "id": record.id.to_string(),
        "attributes": attributes,
    })
}
