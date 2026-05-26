use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::{Document, ErrorDocument};

use crate::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection. Resource existence is enforced by `require_resource_exists`
/// middleware before this runs.
pub(crate) async fn index(
    State(state): State<AppState>,
    Path(resource): Path<String>,
    Query(query): Query<ListQuery>,
) -> Response {
    let limit = i64::from(query.limit.unwrap_or(100).min(1000));
    let offset = i64::from(query.offset.unwrap_or(0));

    match state.client.list(&resource, limit, offset).await {
        Ok(rows) => {
            let data: Vec<Value> = rows
                .into_iter()
                .map(|r| {
                    let mut attributes = if let Value::Object(map) = r.data {
                        map
                    } else {
                        Map::new()
                    };
                    attributes.insert("created_at".into(), json!(r.created_at));
                    attributes.insert("updated_at".into(), json!(r.updated_at));
                    json!({
                        "type": resource,
                        "id": r.id.to_string(),
                        "attributes": attributes,
                    })
                })
                .collect();
            Document::new(data).into_response()
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource, "list failed");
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

/// `GET /v1/{resource}/{id}` — fetch a single record as a JSON:API resource.
/// Resource existence is enforced upstream by `require_resource_exists`.
pub(crate) async fn show(
    State(state): State<AppState>,
    Path((resource, id)): Path<(String, Uuid)>,
) -> Response {
    match state.client.get(&resource, id).await {
        Ok(Some(row)) => {
            let mut attributes = if let Value::Object(map) = row.data {
                map
            } else {
                Map::new()
            };
            attributes.insert("created_at".into(), json!(row.created_at));
            attributes.insert("updated_at".into(), json!(row.updated_at));
            let data = json!({
                "type": resource,
                "id": row.id.to_string(),
                "attributes": attributes,
            });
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
            tracing::error!(error = %err, resource = %resource, id = %id, "get failed");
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
