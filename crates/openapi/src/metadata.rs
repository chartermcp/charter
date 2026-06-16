//! Static path definitions for the admin-only `/v1/metadata/*` registry router.
//!
//! Mirrors the routes declared in `crates/api/src/lib.rs::metadata_router` and
//! the request/response shapes in `crates/api/src/http/inputs.rs` (flat-JSON
//! request bodies) and `crates/api/src/services/{registry_resource,field,
//! permission,webhook}.rs` (`AsResource` JSON:API responses); keep the three in
//! sync by hand (same precedent as `crate::auth::add_auth_paths` mirroring the
//! `/api/auth` router).
//!
//! Unlike the registry-driven resource paths, registry request bodies are plain
//! JSON (`Content-Type: application/json`) while responses are JSON:API
//! documents. Each operation embeds a deterministic `example` under
//! `content.<media>.example` so the docs site can render request/response
//! samples straight from the spec.
//!
//! These paths are opt-in: `build_spec` only emits them when `include_registry`
//! is set (the public `/openapi.json` gates them behind `?registry=true`; the
//! docs site always asks for them).

use serde_json::{Map, Value, json};

use crate::schemas;

const JSON_MEDIA_TYPE: &str = "application/json";
const TAG: &str = "metadata";

/// Stable sample values so generated documents are deterministic. `EXAMPLE_ID`
/// is the row's own id; `EXAMPLE_RESOURCE_ID` is the parent resource a field or
/// permission points at.
const EXAMPLE_ID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
const EXAMPLE_RESOURCE_ID: &str = "7b3e2c4a-1f6d-4b8e-9a0c-2d5e6f7a8b9c";
const EXAMPLE_TIMESTAMP: &str = "2024-01-01T00:00:00Z";

/// Append every `/v1/metadata/{entity}` and `/v1/metadata/{entity}/{id}` path.
/// Emitted only when the caller opted into registry routes.
pub(crate) fn add_registry_paths(paths: &mut Map<String, Value>) {
    for entity in [
        resources_entity(),
        fields_entity(),
        permissions_entity(),
        webhooks_entity(),
    ] {
        entity_paths(paths, &entity);
    }
}

// ---------------------------------------------------------------------------
// Per-entity path assembly
// ---------------------------------------------------------------------------

/// Everything the generic operation builders need to emit one registry
/// entity's collection and item paths.
struct Entity {
    /// URL collection segment / JSON:API `type`, e.g. `resources`.
    key: &'static str,
    /// Singular noun for prose, e.g. `resource`.
    singular: &'static str,
    /// Extra sentence appended to every operation's description (webhooks call
    /// out that delivery is not wired up in this build).
    note: &'static str,
    create_schema: Value,
    create_example: Value,
    update_schema: Value,
    update_example: Value,
    /// Full JSON:API resource object (`type`/`id`/`attributes`/...).
    resource_schema: Value,
    resource_example: Value,
}

fn entity_paths(paths: &mut Map<String, Value>, e: &Entity) {
    paths.insert(
        format!("/v1/metadata/{}", e.key),
        json!({
            "get": list_op(e),
            "post": create_op(e),
        }),
    );
    paths.insert(
        format!("/v1/metadata/{}/{{id}}", e.key),
        json!({
            "parameters": [id_path_parameter()],
            "get": get_op(e),
            "patch": update_op(e),
            "delete": delete_op(e),
        }),
    );
}

fn list_op(e: &Entity) -> Value {
    json!({
        "summary": format!("List {}", e.key),
        "description": describe(e, "Return every registry entry."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "responses": {
            "200": jsonapi_response(
                format!("A collection of {}", e.key),
                collection_schema(e.resource_schema.clone()),
                json!({ "data": [e.resource_example.clone()] }),
            ),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
        }
    })
}

fn create_op(e: &Entity) -> Value {
    json!({
        "summary": format!("Create a {} entry", e.singular),
        "description": describe(e, "Add a new registry entry. The request body is plain JSON; \
            unknown keys are ignored."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "requestBody": json_request(e.create_schema.clone(), e.create_example.clone()),
        "responses": {
            "201": jsonapi_response(
                format!("The created {}", e.singular),
                single_schema(e.resource_schema.clone()),
                json!({ "data": e.resource_example.clone() }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
            "422": schemas::error_response("Validation failed"),
        }
    })
}

fn get_op(e: &Entity) -> Value {
    json!({
        "summary": format!("Fetch a {} entry", e.singular),
        "description": describe(e, "Return a single registry entry by id."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "responses": {
            "200": jsonapi_response(
                format!("The requested {}", e.singular),
                single_schema(e.resource_schema.clone()),
                json!({ "data": e.resource_example.clone() }),
            ),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
            "404": schemas::error_response("No entry with that id"),
        }
    })
}

fn update_op(e: &Entity) -> Value {
    json!({
        "summary": format!("Update a {} entry", e.singular),
        "description": describe(e, "Patch a registry entry. Only the keys present in the body are \
            applied; immutable columns (`name`, `resource_id`) are omitted."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "requestBody": json_request(e.update_schema.clone(), e.update_example.clone()),
        "responses": {
            "200": jsonapi_response(
                format!("The updated {}", e.singular),
                single_schema(e.resource_schema.clone()),
                json!({ "data": e.resource_example.clone() }),
            ),
            "400": schemas::error_response("Malformed JSON body"),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
            "404": schemas::error_response("No entry with that id"),
            "422": schemas::error_response("Validation failed"),
        }
    })
}

fn delete_op(e: &Entity) -> Value {
    json!({
        "summary": format!("Delete a {} entry", e.singular),
        "description": describe(e, "Remove a registry entry by id."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "responses": {
            "204": { "description": "The entry was deleted" },
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
            "404": schemas::error_response("No entry with that id"),
        }
    })
}

/// Compose an operation description with the entity's standing note (if any).
fn describe(e: &Entity, body: &str) -> String {
    let mut text = format!("Admin-only registry endpoint. {body}");
    if !e.note.is_empty() {
        text.push(' ');
        text.push_str(e.note);
    }
    text
}

// ---------------------------------------------------------------------------
// Entities — request/response schemas mirror the api crate's input structs and
// `AsResource` impls. Keep field lists and names in sync by hand.
// ---------------------------------------------------------------------------

fn resources_entity() -> Entity {
    Entity {
        key: "resources",
        singular: "resource",
        note: "",
        create_schema: json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "description": "Collection identifier (Postgres identifier rules)" },
                "description": { "type": ["string", "null"] },
                "enabled": { "type": "boolean", "default": true },
                "read_only": { "type": "boolean", "default": false },
                "allow_anonymous_access": { "type": "boolean", "default": false }
            }
        }),
        create_example: json!({
            "name": "products",
            "description": "Product catalog",
            "enabled": true
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "description": { "type": ["string", "null"] },
                "enabled": { "type": "boolean" },
                "read_only": { "type": "boolean" },
                "allow_anonymous_access": { "type": "boolean" }
            }
        }),
        update_example: json!({ "enabled": false }),
        resource_schema: resource_object_schema(
            "resources",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "description": { "type": ["string", "null"] },
                    "enabled": { "type": "boolean" },
                    "read_only": { "type": "boolean" },
                    "allow_anonymous_access": { "type": "boolean" },
                    "created_at": { "type": "string", "format": "date-time" },
                    "updated_at": { "type": "string", "format": "date-time" }
                }
            }),
            None,
        ),
        resource_example: resource_object_example(
            "resources",
            json!({
                "name": "products",
                "description": "Product catalog",
                "enabled": true,
                "read_only": false,
                "allow_anonymous_access": false,
                "created_at": EXAMPLE_TIMESTAMP,
                "updated_at": EXAMPLE_TIMESTAMP
            }),
            None,
        ),
    }
}

fn fields_entity() -> Entity {
    let field_type = json!({
        "type": "string",
        "enum": ["string", "number", "boolean", "datetime", "timestamp", "json", "uuid", "text", "enum", "relation"]
    });
    Entity {
        key: "fields",
        singular: "field",
        note: "",
        create_schema: json!({
            "type": "object",
            "required": ["resource_id", "name", "type"],
            "properties": {
                "resource_id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "type": field_type,
                "required": { "type": "boolean", "default": false },
                "sortable": { "type": "boolean", "default": false },
                "searchable": { "type": "boolean", "default": false },
                "unique": { "type": "boolean", "default": false },
                "display_name": { "type": ["string", "null"] },
                "description": { "type": ["string", "null"] },
                "content_type": { "type": ["string", "null"] },
                "default_value": { "description": "Any JSON value; the column default" },
                "enum_values": { "type": ["array", "null"], "items": { "type": "string" }, "description": "Required when `type` is `enum`" },
                "validations": { "type": ["array", "null"], "items": { "type": "object" } },
                "generated_from": { "description": "Generator spec for computed fields" },
                "relations": { "type": ["object", "null"], "description": "Required when `type` is `relation` (`resource`, `field`, `type`)" }
            }
        }),
        create_example: json!({
            "resource_id": EXAMPLE_RESOURCE_ID,
            "name": "price",
            "type": "number",
            "required": true,
            "sortable": true
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "type": { "type": "string" },
                "required": { "type": "boolean" },
                "sortable": { "type": "boolean" },
                "searchable": { "type": "boolean" },
                "unique": { "type": "boolean" },
                "display_name": { "type": ["string", "null"] },
                "description": { "type": ["string", "null"] },
                "content_type": { "type": ["string", "null"] },
                "default_value": {},
                "enum_values": { "type": ["array", "null"], "items": { "type": "string" } },
                "validations": { "type": ["array", "null"], "items": { "type": "object" } },
                "generated_from": {},
                "relations": { "type": ["object", "null"] }
            }
        }),
        update_example: json!({ "searchable": true }),
        resource_schema: resource_object_schema(
            "fields",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "type": { "type": "string" },
                    "required": { "type": "boolean" },
                    "sortable": { "type": "boolean" },
                    "searchable": { "type": "boolean" },
                    "unique": { "type": "boolean" },
                    "display_name": { "type": ["string", "null"] },
                    "description": { "type": ["string", "null"] },
                    "content_type": { "type": ["string", "null"] },
                    "default_value": {},
                    "enum_values": { "type": ["array", "null"], "items": { "type": "string" } },
                    "validations": { "type": ["array", "null"], "items": { "type": "object" } },
                    "generated_from": {},
                    "relations": { "type": ["object", "null"] },
                    "created_at": { "type": "string", "format": "date-time" },
                    "updated_at": { "type": "string", "format": "date-time" }
                }
            }),
            Some(resource_relationship_schema()),
        ),
        resource_example: resource_object_example(
            "fields",
            json!({
                "name": "price",
                "type": "number",
                "required": true,
                "sortable": true,
                "searchable": false,
                "unique": false,
                "display_name": "Price",
                "description": null,
                "content_type": null,
                "default_value": null,
                "enum_values": null,
                "validations": null,
                "generated_from": null,
                "relations": null,
                "created_at": EXAMPLE_TIMESTAMP,
                "updated_at": EXAMPLE_TIMESTAMP
            }),
            Some(resource_relationship_example()),
        ),
    }
}

fn permissions_entity() -> Entity {
    let action = json!({ "type": "string", "enum": ["create", "read", "update", "delete"] });
    Entity {
        key: "permissions",
        singular: "permission",
        note: "",
        create_schema: json!({
            "type": "object",
            "required": ["resource_id", "role", "action"],
            "properties": {
                "resource_id": { "type": "string", "format": "uuid" },
                "role": { "type": "string" },
                "action": action,
                "fields": { "type": "array", "items": { "type": "string" }, "description": "Field names the rule grants; defaults to empty" },
                "filters": { "type": ["array", "null"], "items": { "type": "object" } },
                "checks": { "type": ["array", "null"], "items": { "type": "object" } }
            }
        }),
        create_example: json!({
            "resource_id": EXAMPLE_RESOURCE_ID,
            "role": "agent",
            "action": "read",
            "fields": ["name", "price"]
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "role": { "type": "string" },
                "action": { "type": "string", "enum": ["create", "read", "update", "delete"] },
                "fields": { "type": "array", "items": { "type": "string" } },
                "filters": { "type": ["array", "null"], "items": { "type": "object" } },
                "checks": { "type": ["array", "null"], "items": { "type": "object" } }
            }
        }),
        update_example: json!({ "fields": ["name"] }),
        resource_schema: resource_object_schema(
            "permissions",
            json!({
                "type": "object",
                "properties": {
                    "role": { "type": "string" },
                    "action": { "type": "string" },
                    "fields": { "type": "array", "items": { "type": "string" } },
                    "filters": { "type": ["array", "null"], "items": { "type": "object" } },
                    "checks": { "type": ["array", "null"], "items": { "type": "object" } },
                    "created_at": { "type": "string", "format": "date-time" },
                    "updated_at": { "type": "string", "format": "date-time" }
                }
            }),
            Some(resource_relationship_schema()),
        ),
        resource_example: resource_object_example(
            "permissions",
            json!({
                "role": "agent",
                "action": "read",
                "fields": ["name", "price"],
                "filters": null,
                "checks": null,
                "created_at": EXAMPLE_TIMESTAMP,
                "updated_at": EXAMPLE_TIMESTAMP
            }),
            Some(resource_relationship_example()),
        ),
    }
}

fn webhooks_entity() -> Entity {
    Entity {
        key: "webhooks",
        singular: "webhook",
        note: "Webhook delivery is not implemented in this build; these \
               endpoints manage the registry rows only.",
        create_schema: json!({
            "type": "object",
            "required": ["name", "url", "event_pattern"],
            "properties": {
                "name": { "type": "string" },
                "url": { "type": "string", "format": "uri" },
                "event_pattern": { "type": "string", "description": "Event glob, e.g. `products.*`" },
                "enabled": { "type": "boolean", "default": true },
                "headers": { "type": ["object", "null"], "additionalProperties": { "type": "string" } },
                "retry_config": retry_config_schema(),
                "field_ids": { "type": ["array", "null"], "items": { "type": "string" } }
            }
        }),
        create_example: json!({
            "name": "Order notifier",
            "url": "https://example.com/hooks/orders",
            "event_pattern": "products.*",
            "enabled": true
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "url": { "type": "string", "format": "uri" },
                "event_pattern": { "type": "string" },
                "enabled": { "type": "boolean" },
                "headers": { "type": ["object", "null"], "additionalProperties": { "type": "string" } },
                "retry_config": retry_config_schema(),
                "field_ids": { "type": ["array", "null"], "items": { "type": "string" } }
            }
        }),
        update_example: json!({ "enabled": false }),
        resource_schema: resource_object_schema(
            "webhooks",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "url": { "type": "string", "format": "uri" },
                    "event_pattern": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "headers": { "type": ["object", "null"], "additionalProperties": { "type": "string" } },
                    "retry_config": retry_config_schema(),
                    "field_ids": { "type": ["array", "null"], "items": { "type": "string" } },
                    "created_at": { "type": "string", "format": "date-time" },
                    "updated_at": { "type": "string", "format": "date-time" }
                }
            }),
            None,
        ),
        resource_example: resource_object_example(
            "webhooks",
            json!({
                "name": "Order notifier",
                "url": "https://example.com/hooks/orders",
                "event_pattern": "products.*",
                "enabled": true,
                "headers": { "X-Token": "shhh" },
                "retry_config": {
                    "max_attempts": 5,
                    "backoff_multiplier": 2.0,
                    "initial_delay_ms": 1000,
                    "max_delay_ms": 60000
                },
                "field_ids": null,
                "created_at": EXAMPLE_TIMESTAMP,
                "updated_at": EXAMPLE_TIMESTAMP
            }),
            None,
        ),
    }
}

// ---------------------------------------------------------------------------
// Shared schema / example fragments
// ---------------------------------------------------------------------------

fn admin_security() -> Value {
    json!([{ "BearerAuth": [] }])
}

/// `requestBody` for a plain-JSON registry endpoint, with an embedded example.
fn json_request(schema: Value, example: Value) -> Value {
    json!({
        "required": true,
        "content": {
            JSON_MEDIA_TYPE: media_object(schema, example)
        }
    })
}

/// A JSON:API success response with an embedded example.
fn jsonapi_response(description: String, schema: Value, example: Value) -> Value {
    json!({
        "description": description,
        "content": {
            schemas::JSONAPI_MEDIA_TYPE: media_object(schema, example)
        }
    })
}

/// One `content.<media>` entry: schema + embedded example.
fn media_object(schema: Value, example: Value) -> Value {
    let mut media = Map::new();
    media.insert("schema".to_owned(), schema);
    media.insert("example".to_owned(), example);
    Value::Object(media)
}

/// `{ data: <resource> }`.
fn single_schema(resource: Value) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": { "data": resource }
    })
}

/// `{ data: [<resource>] }`.
fn collection_schema(resource: Value) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": { "type": "array", "items": resource }
        }
    })
}

/// A JSON:API resource object schema with the given `type` and attributes, and
/// an optional `relationships` sub-schema.
fn resource_object_schema(
    type_name: &str,
    attributes: Value,
    relationships: Option<Value>,
) -> Value {
    let mut props = Map::new();
    props.insert(
        "type".to_owned(),
        json!({ "type": "string", "const": type_name }),
    );
    props.insert(
        "id".to_owned(),
        json!({ "type": "string", "format": "uuid" }),
    );
    props.insert("attributes".to_owned(), attributes);
    if let Some(rel) = relationships {
        props.insert("relationships".to_owned(), rel);
    }
    json!({
        "type": "object",
        "required": ["type", "id", "attributes"],
        "properties": Value::Object(props)
    })
}

/// A JSON:API resource object example with `EXAMPLE_ID` as its id.
fn resource_object_example(
    type_name: &str,
    attributes: Value,
    relationships: Option<Value>,
) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_owned(), json!(type_name));
    obj.insert("id".to_owned(), json!(EXAMPLE_ID));
    obj.insert("attributes".to_owned(), attributes);
    if let Some(rel) = relationships {
        obj.insert("relationships".to_owned(), rel);
    }
    Value::Object(obj)
}

/// `relationships` sub-schema for entities that belong to a resource.
fn resource_relationship_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "resource": {
                "type": "object",
                "properties": {
                    "data": {
                        "type": "object",
                        "properties": {
                            "type": { "type": "string", "const": "resources" },
                            "id": { "type": "string", "format": "uuid" }
                        }
                    }
                }
            }
        }
    })
}

fn resource_relationship_example() -> Value {
    json!({
        "resource": { "data": { "type": "resources", "id": EXAMPLE_RESOURCE_ID } }
    })
}

/// Retry policy object (`RetryConfigInput`). Nullable in every context it
/// appears.
fn retry_config_schema() -> Value {
    json!({
        "type": ["object", "null"],
        "required": ["max_attempts", "backoff_multiplier", "initial_delay_ms", "max_delay_ms"],
        "properties": {
            "max_attempts": { "type": "integer", "format": "int32", "minimum": 1, "maximum": 50 },
            "backoff_multiplier": { "type": "number", "minimum": 1.0, "maximum": 10.0 },
            "initial_delay_ms": { "type": "integer", "format": "int64" },
            "max_delay_ms": { "type": "integer", "format": "int64" }
        }
    })
}

fn id_path_parameter() -> Value {
    json!({
        "name": "id",
        "in": "path",
        "required": true,
        "schema": { "type": "string", "format": "uuid" }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_spec;

    /// Every registry path key and its verbs, as emitted by
    /// `add_registry_paths`.
    const EXPECTED: &[(&str, &[&str])] = &[
        ("/v1/metadata/resources", &["get", "post"]),
        ("/v1/metadata/resources/{id}", &["get", "patch", "delete"]),
        ("/v1/metadata/fields", &["get", "post"]),
        ("/v1/metadata/fields/{id}", &["get", "patch", "delete"]),
        ("/v1/metadata/permissions", &["get", "post"]),
        ("/v1/metadata/permissions/{id}", &["get", "patch", "delete"]),
        ("/v1/metadata/webhooks", &["get", "post"]),
        ("/v1/metadata/webhooks/{id}", &["get", "patch", "delete"]),
    ];

    #[test]
    fn registry_paths_present_only_when_opted_in() {
        let off = build_spec(&[], &[], &[], false);
        assert!(
            off["paths"]["/v1/metadata/resources"].is_null(),
            "registry paths must be gated behind include_registry"
        );

        let on = build_spec(&[], &[], &[], true);
        for (path, verbs) in EXPECTED {
            for verb in *verbs {
                assert!(
                    on["paths"][path][verb].is_object(),
                    "expected {verb} {path}"
                );
            }
        }
    }

    #[test]
    fn create_documents_schema_and_example() {
        let spec = build_spec(&[], &[], &[], true);
        let body = &spec["paths"]["/v1/metadata/fields"]["post"]["requestBody"];
        let content = &body["content"][JSON_MEDIA_TYPE];
        let required: Vec<&str> = content["schema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(required, vec!["resource_id", "name", "type"]);
        assert_eq!(content["example"]["type"].as_str(), Some("number"));
    }

    #[test]
    fn responses_embed_jsonapi_examples() {
        let spec = build_spec(&[], &[], &[], true);

        // Create → 201 with a single typed resource object.
        let created = &spec["paths"]["/v1/metadata/resources"]["post"]["responses"]["201"];
        let example = &created["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert_eq!(example["data"]["type"].as_str(), Some("resources"));
        assert_eq!(
            example["data"]["attributes"]["name"].as_str(),
            Some("products")
        );

        // List → 200 with an array under data.
        let listed = &spec["paths"]["/v1/metadata/permissions"]["get"]["responses"]["200"];
        let example = &listed["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert!(example["data"].as_array().is_some());

        // Webhooks never expose the signing secret.
        let hook = &spec["paths"]["/v1/metadata/webhooks"]["get"]["responses"]["200"]["content"]
            [schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
        assert!(hook["attributes"]["secret"].is_null());
    }

    #[test]
    fn delete_is_no_content() {
        let spec = build_spec(&[], &[], &[], true);
        let del = &spec["paths"]["/v1/metadata/resources/{id}"]["delete"];
        assert!(del["responses"]["204"]["description"].is_string());
        assert!(
            del["responses"]["204"]["content"].is_null(),
            "204 must be description-only"
        );
    }

    #[test]
    fn all_ops_require_admin_bearer() {
        let spec = build_spec(&[], &[], &[], true);
        for (path, verbs) in EXPECTED {
            for verb in *verbs {
                let op = &spec["paths"][path][verb];
                assert!(
                    op["security"][0].get("BearerAuth").is_some(),
                    "{verb} {path} must require BearerAuth"
                );
                assert!(
                    op["responses"]["403"].is_object(),
                    "{verb} {path} must document a 403"
                );
            }
        }
    }

    #[test]
    fn webhook_note_calls_out_unimplemented_delivery() {
        let spec = build_spec(&[], &[], &[], true);
        let desc = spec["paths"]["/v1/metadata/webhooks"]["post"]["description"]
            .as_str()
            .unwrap();
        assert!(desc.contains("delivery is not implemented"));
    }

    #[test]
    fn related_entities_carry_resource_relationship() {
        let spec = build_spec(&[], &[], &[], true);
        for key in ["fields", "permissions"] {
            let example = &spec["paths"][&format!("/v1/metadata/{key}")]["get"]["responses"]["200"]
                ["content"][schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
            assert_eq!(
                example["relationships"]["resource"]["data"]["type"].as_str(),
                Some("resources"),
                "{key} entries point at their resource"
            );
        }
    }
}
