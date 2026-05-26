use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::{Document, ErrorDocument};

use crate::AppState;
use crate::context::ResourceContext;

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection, projected to the fields the caller's role is permitted to see
/// (per the `ResourceContext` injected by the `resource_context` middleware).
pub(crate) async fn index(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Query(query): Query<ListQuery>,
) -> Response {
    let limit = i64::from(query.limit.unwrap_or(100).min(1000));
    let offset = i64::from(query.offset.unwrap_or(0));
    let resource_name = ctx.resource.name.as_str();

    match state.client.list(resource_name, limit, offset).await {
        Ok(rows) => {
            let data: Vec<Value> = rows
                .into_iter()
                .map(|r| to_resource_object(resource_name, r, &ctx.allowed_fields))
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

fn to_resource_object(resource: &str, record: Record, allowed_fields: &[FieldRow]) -> Value {
    let source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut attributes = Map::new();
    for field in allowed_fields {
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
