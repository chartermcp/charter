//! Minimal JSON:API 1.1 response types. Handlers convert a DB row into a
//! [`Resource`] via [`AsResource`], wrap it in [`Document`] or [`Collection`],
//! and return it; `IntoResponse` sets `Content-Type: application/vnd.api+json`.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kernel::validation::JSONAPI_CONTENT_TYPE;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

/// JSON:API resource object.
#[derive(Debug, Serialize)]
pub(crate) struct Resource {
    #[serde(rename = "type")]
    pub type_name: &'static str,
    pub id: String,
    pub attributes: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationships: Option<Value>,
}

/// Single-resource document: `{"data": { ... }}`.
#[derive(Debug, Serialize)]
pub(crate) struct Document {
    pub data: Resource,
}

/// Collection document: `{"data": [ ... ]}`.
#[derive(Debug, Serialize)]
pub(crate) struct Collection {
    pub data: Vec<Resource>,
}

/// Convert a row into a JSON:API resource object.
pub(crate) trait AsResource {
    fn as_resource(&self) -> Resource;
}

/// Build a `data.relationships` value with one entry per `(name, related_type, id)`.
pub(crate) fn relationships(items: &[(&str, &'static str, Uuid)]) -> Value {
    let map: serde_json::Map<String, Value> = items
        .iter()
        .map(|(name, related_type, id)| {
            (
                (*name).to_owned(),
                serde_json::json!({
                    "data": { "type": related_type, "id": id.to_string() }
                }),
            )
        })
        .collect();
    Value::Object(map)
}

/// Build a `data.relationships` value pointing at a single related resource.
pub(crate) fn one_relationship(name: &str, related_type: &'static str, id: Uuid) -> Value {
    relationships(&[(name, related_type, id)])
}

fn into_jsonapi_response<T: Serialize>(status: StatusCode, body: T) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = Response::new(bytes.into());
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(JSONAPI_CONTENT_TYPE),
    );
    resp
}

impl IntoResponse for Document {
    fn into_response(self) -> Response {
        into_jsonapi_response(StatusCode::OK, self)
    }
}

impl IntoResponse for Collection {
    fn into_response(self) -> Response {
        into_jsonapi_response(StatusCode::OK, self)
    }
}

/// 201 Created wrapper — `POST` returns the new resource with this status.
pub(crate) struct Created(pub Document);

impl IntoResponse for Created {
    fn into_response(self) -> Response {
        into_jsonapi_response(StatusCode::CREATED, self.0)
    }
}
