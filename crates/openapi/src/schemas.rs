//! Reusable component schemas referenced from generated path operations.
//!
//! Kept out of [`spec`](super::spec) so the per-resource generator stays
//! readable. Anything that doesn't depend on the imported registry lives
//! here.

use serde_json::{Value, json};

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
        "description": "Charter-issued session token or API key (`Authorization: Bearer <token>`)."
    })
}

/// An error response body: the shared JSON:API `ErrorDocument` with a
/// per-status description. Used by the resource, registry, and auth path
/// generators.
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

/// JSON:API media type used by every resource endpoint. Pulled into a const
/// so any future change touches one line.
pub(crate) const JSONAPI_MEDIA_TYPE: &str = "application/vnd.api+json";
