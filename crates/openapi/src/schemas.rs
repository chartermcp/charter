//! Reusable component schemas referenced from generated path operations.
//! Kept out of [`spec`](super::spec) so the per-resource generator stays readable.

use serde_json::{Map, Value, json};

/// Build the `components` object. `security_schemes` is added unconditionally
/// so consumers can reuse `BearerAuth` even on resource endpoints they secure
/// themselves.
pub(crate) fn components() -> Value {
    json!({
        "schemas": {
            "ErrorDocument": error_document_schema(),
            "ErrorObject": error_object_schema(),
            "ErrorSource": error_source_schema(),
        },
        "securitySchemes": {
            "BearerAuth": bearer_auth_scheme(),
        },
    })
}

fn error_document_schema() -> Value {
    json!({
        "type": "object",
        "required": ["errors"],
        "properties": {
            "errors": {
                "type": "array",
                "items": { "$ref": "#/components/schemas/ErrorObject" },
            }
        }
    })
}

fn error_object_schema() -> Value {
    json!({
        "type": "object",
        "required": ["status", "code", "title", "detail"],
        "properties": {
            "status": { "type": "string", "description": "HTTP status as a string" },
            "code": { "type": "string", "description": "Machine-readable error code" },
            "title": { "type": "string" },
            "detail": { "type": "string" },
            "source": { "$ref": "#/components/schemas/ErrorSource" }
        }
    })
}

fn error_source_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "pointer": { "type": "string", "description": "JSON Pointer per RFC 6901" },
            "parameter": { "type": "string", "description": "Offending query parameter name" }
        }
    })
}

fn bearer_auth_scheme() -> Value {
    json!({
        "type": "http",
        "scheme": "bearer",
        "description": "Charter-issued short-lived access token (PASETO v4.local), or an opaque API key during migration (`Authorization: Bearer <token>`). Obtain access tokens via sign-in/`POST /api/auth/refresh` (session) or `POST /api/auth/exchange` (API key)."
    })
}

/// An error response body: the shared JSON:API `ErrorDocument` with a
/// per-status description.
pub(crate) fn error_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": "#/components/schemas/ErrorDocument" }
            }
        }
    })
}

/// JSON:API media type used by every resource endpoint.
pub(crate) const JSONAPI_MEDIA_TYPE: &str = "application/vnd.api+json";

/// Plain JSON media type used by endpoints that don't speak JSON:API
/// (auth and metadata registry request bodies).
pub(crate) const JSON_MEDIA_TYPE: &str = "application/json";

/// One `content.<media>` entry: schema + embedded example.
pub(crate) fn media_object(schema: Value, example: Value) -> Value {
    let mut media = Map::new();
    media.insert("schema".to_owned(), schema);
    media.insert("example".to_owned(), example);
    Value::Object(media)
}

/// A JSON:API success response with an embedded example.
///
/// Shared by every module that emits operations, so the `content` shape is
/// described in exactly one place.
pub(crate) fn jsonapi_response(description: &str, schema: Value, example: Value) -> Value {
    json!({
        "description": description,
        "content": {
            JSONAPI_MEDIA_TYPE: media_object(schema, example)
        }
    })
}

/// `requestBody` for a plain-JSON endpoint, with an embedded example.
pub(crate) fn json_request(schema: Value, example: Value) -> Value {
    json!({
        "required": true,
        "content": {
            JSON_MEDIA_TYPE: media_object(schema, example)
        }
    })
}

/// A required `{id}` path parameter (UUID).
pub(crate) fn id_path_parameter() -> Value {
    json!({
        "name": "id",
        "in": "path",
        "required": true,
        "schema": { "type": "string", "format": "uuid" }
    })
}
