//! Minimal JSON:API 1.1 response types.
//!
//! Each registry handler converts its DB row type into a [`Resource`] via the
//! [`AsResource`] trait, wraps it in [`Document`] (single) or [`Collection`]
//! (many), and returns. The `IntoResponse` impls set
//! `Content-Type: application/vnd.api+json` and serialize the JSON:API
//! document.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;
use validation::JSONAPI_CONTENT_TYPE;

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

/// Convert a row into a JSON:API resource object. The type name (the URL
/// collection segment — `resources`, `fields`, …) is provided by the impl.
pub(crate) trait AsResource {
    fn as_resource(&self) -> Resource;
}

/// Build a `data.relationships` value pointing at a single related resource.
pub(crate) fn one_relationship(name: &str, related_type: &'static str, id: Uuid) -> Value {
    serde_json::json!({
        name: {
            "data": { "type": related_type, "id": id.to_string() }
        }
    })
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
