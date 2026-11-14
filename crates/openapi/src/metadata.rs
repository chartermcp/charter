//! Static path definitions for the admin-only `/registry/*` registry router.
//!
//! Mirrors `crates/server/src/handlers/metadata/{mod,inputs,resources,fields,
//! permissions,webhooks}.rs` — keep in sync by hand. Request bodies are plain
//! JSON; responses are JSON:API with a deterministic embedded `example`.
//! Opt-in: emitted only when `build_spec` is called with `include_registry`.

use serde_json::{Map, Value, json};

use crate::schemas;
use crate::schemas::{id_path_parameter, json_request, jsonapi_response};

const TAG: &str = "metadata";

/// Stable sample values for deterministic generated examples: `EXAMPLE_ID` is
/// the row's own id, `EXAMPLE_RESOURCE_ID` the parent resource it points at.
const EXAMPLE_ID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
const EXAMPLE_RESOURCE_ID: &str = "7b3e2c4a-1f6d-4b8e-9a0c-2d5e6f7a8b9c";
const EXAMPLE_FIELD_ID: &str = "9c0a1b2d-4e5f-4a6b-8c7d-1e2f3a4b5c6d";
const EXAMPLE_TIMESTAMP: &str = "2024-01-01T00:00:00Z";

/// Append every `/registry/{entity}` and `/registry/{entity}/{id}` path, plus
/// the nested `/registry/resources/{resource}/fields[/{field}]` bindings.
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
    resource_fields_paths(paths);
    ledger_paths(paths);
}

/// The resource↔field binding paths. Nested under a resource rather than a
/// flat `/registry/{key}` collection, so they're built by hand instead of
/// through `entity_paths`.
fn resource_fields_paths(paths: &mut Map<String, Value>) {
    let e = resource_fields_entity();
    paths.insert(
        "/registry/resources/{resource}/fields".to_owned(),
        json!({
            "parameters": [id_or_name_path_parameter("resource")],
            "get": list_op(&e),
            "post": create_op(&e),
        }),
    );
    paths.insert(
        "/registry/resources/{resource}/fields/{field}".to_owned(),
        json!({
            "parameters": [
                id_or_name_path_parameter("resource"),
                id_or_name_path_parameter("field"),
            ],
            "get": get_op(&e),
            "patch": update_op(&e),
            "delete": delete_op(&e),
        }),
    );
}

/// Read-only audit log. Mounted at `/registry/ledger` even when registry CRUD
/// is present; still operator-only, so it ships with the other registry paths.
fn ledger_paths(paths: &mut Map<String, Value>) {
    let resource = resource_object_schema(
        "ledger",
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string" },
                "subject": { "description": "Actor: `{type, id, label?}`" },
                "object": { "description": "Target: `{type, id, label?}`" },
                "scope": {},
                "data": {},
                "context": {},
                "idempotency_key": { "type": ["string", "null"] },
                "at": { "type": "string", "format": "date-time" },
                "created_at": { "type": "string", "format": "date-time" }
            }
        }),
        None,
    );
    let example = resource_object_example(
        "ledger",
        json!({
            "action": "created",
            "subject": { "type": "user", "id": EXAMPLE_RESOURCE_ID },
            "object": { "type": "resource", "id": EXAMPLE_FIELD_ID },
            "scope": null,
            "data": {},
            "context": {},
            "idempotency_key": null,
            "at": EXAMPLE_TIMESTAMP,
            "created_at": EXAMPLE_TIMESTAMP
        }),
        None,
    );
    paths.insert(
        "/registry/ledger".to_owned(),
        json!({
            "get": {
                "summary": "List ledger entries",
                "description": "Admin-only registry endpoint. Return audit rows, newest first. \
                    There is no write route: rows are appended by the server.",
                "tags": [TAG, "ledger"],
                "security": admin_security(),
                "parameters": [
                    { "name": "action", "in": "query", "schema": { "type": "string" } },
                    { "name": "subject_type", "in": "query", "schema": { "type": "string" } },
                    { "name": "subject_id", "in": "query", "schema": { "type": "string" } },
                    {
                        "name": "_limit",
                        "in": "query",
                        "schema": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 }
                    },
                    {
                        "name": "_offset",
                        "in": "query",
                        "schema": { "type": "integer", "minimum": 0, "default": 0 }
                    }
                ],
                "responses": {
                    "200": jsonapi_response(
                        "A page of ledger entries",
                        collection_schema(&resource),
                        json!({ "data": [example] }),
                    ),
                    "401": schemas::error_response("Authentication required"),
                    "403": schemas::error_response("Caller is not an admin"),
                }
            }
        }),
    );
    paths.insert(
        "/registry/ledger/{id}".to_owned(),
        json!({
            "parameters": [id_path_parameter()],
            "get": {
                "summary": "Fetch a ledger entry",
                "description": "Admin-only registry endpoint. Return one audit row by id.",
                "tags": [TAG, "ledger"],
                "security": admin_security(),
                "responses": {
                    "200": jsonapi_response(
                        "The requested ledger entry",
                        single_schema(&resource),
                        json!({ "data": example }),
                    ),
                    "401": schemas::error_response("Authentication required"),
                    "403": schemas::error_response("Caller is not an admin"),
                    "404": schemas::error_response("No entry with that id"),
                }
            }
        }),
    );
}

/// A required path parameter that resolves by UUID or by name (used for the
/// nested resource/field bindings, which accept either).
fn id_or_name_path_parameter(name: &'static str) -> Value {
    json!({
        "name": name,
        "in": "path",
        "required": true,
        "schema": { "type": "string" },
        "description": "UUID or name"
    })
}

/// Everything the generic operation builders need to emit one registry
/// entity's collection and item paths.
struct Entity {
    /// URL collection segment / JSON:API `type`, e.g. `resources`.
    key: &'static str,
    /// Singular noun for prose, e.g. `resource`.
    singular: &'static str,
    /// Extra sentence appended to every operation's description (webhooks
    /// explain that deliveries are dispatched asynchronously by the queue).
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
        format!("/registry/{}", e.key),
        json!({
            "get": list_op(e),
            "post": create_op(e),
        }),
    );
    paths.insert(
        format!("/registry/{}/{{id}}", e.key),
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
        "summary": summary(e, format!("List {}", e.key), "List attached fields"),
        "description": describe(e, "Return every registry entry."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "responses": {
            "200": jsonapi_response(
                &format!("A collection of {}", e.key),
                collection_schema(&e.resource_schema),
                json!({ "data": [e.resource_example.clone()] }),
            ),
            "401": schemas::error_response("Authentication required"),
            "403": schemas::error_response("Caller is not an admin"),
        }
    })
}

fn create_op(e: &Entity) -> Value {
    json!({
        "summary": summary(e, format!("Create a {} entry", e.singular), "Attach field"),
        "description": describe(e, "Add a new registry entry. The request body is plain JSON; \
            unknown keys are ignored."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "requestBody": json_request(e.create_schema.clone(), e.create_example.clone()),
        "responses": {
            "201": jsonapi_response(
                &format!("The created {}", e.singular),
                single_schema(&e.resource_schema),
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
        "summary": summary(e, format!("Fetch a {} entry", e.singular), "Fetch attached field"),
        "description": describe(e, "Return a single registry entry by id."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "responses": {
            "200": jsonapi_response(
                &format!("The requested {}", e.singular),
                single_schema(&e.resource_schema),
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
        "summary": summary(
            e,
            format!("Update a {} entry", e.singular),
            "Update field binding",
        ),
        "description": describe(e, "Patch a registry entry. Only the keys present in the body are \
            applied; immutable columns (`name`, `resource_id`) are omitted."),
        "tags": [TAG, e.key],
        "security": admin_security(),
        "requestBody": json_request(e.update_schema.clone(), e.update_example.clone()),
        "responses": {
            "200": jsonapi_response(
                &format!("The updated {}", e.singular),
                single_schema(&e.resource_schema),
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
        "summary": summary(e, format!("Delete a {} entry", e.singular), "Detach field"),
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
/// Binding operations use domain verbs (attach / detach). Every other
/// registry entity keeps the generic CRUD summary.
fn summary(e: &Entity, generic: String, when_binding: &'static str) -> String {
    if e.key == "resource-fields" {
        when_binding.to_owned()
    } else {
        generic
    }
}

fn describe(e: &Entity, body: &str) -> String {
    let mut text = format!("Admin-only registry endpoint. {body}");
    if !e.note.is_empty() {
        text.push(' ');
        text.push_str(e.note);
    }
    text
}

// Request/response schemas below mirror the api crate's input structs and
// `AsResource` impls. Keep field lists and names in sync by hand.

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
        note: "A field is a reusable definition, shared across resources; per-resource \
               rules (`required`, `sortable`, …) live on the binding at \
               `/registry/resources/{resource}/fields`.",
        create_schema: json!({
            "type": "object",
            "required": ["name", "type"],
            "properties": {
                "name": { "type": "string" },
                "type": field_type,
                "display_name": { "type": ["string", "null"] },
                "description": { "type": ["string", "null"] },
                "content_type": { "type": ["string", "null"] },
                "enum_values": { "type": ["array", "null"], "items": { "type": "string" }, "description": "Required when `type` is `enum`" },
                "relations": {
                    "type": ["object", "null"],
                    "description": "Required when `type` is `relation`. Object keys: `resource` (target resource name), `field` (defaults to `id`), `type` (`many-to-one`, `one-to-one`, `one-to-many`, or `many-to-many`), optional `name` (alias for `?include=`)."
                }
            }
        }),
        create_example: json!({
            "name": "price",
            "type": "number",
            "display_name": "Price"
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "type": { "type": "string" },
                "display_name": { "type": ["string", "null"] },
                "description": { "type": ["string", "null"] },
                "content_type": { "type": ["string", "null"] },
                "enum_values": { "type": ["array", "null"], "items": { "type": "string" } },
                "relations": { "type": ["object", "null"] }
            }
        }),
        update_example: json!({ "description": "Unit price in USD" }),
        resource_schema: resource_object_schema(
            "fields",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "type": { "type": "string" },
                    "display_name": { "type": ["string", "null"] },
                    "description": { "type": ["string", "null"] },
                    "content_type": { "type": ["string", "null"] },
                    "enum_values": { "type": ["array", "null"], "items": { "type": "string" } },
                    "relations": { "type": ["object", "null"] },
                    "created_at": { "type": "string", "format": "date-time" },
                    "updated_at": { "type": "string", "format": "date-time" }
                }
            }),
            None,
        ),
        resource_example: resource_object_example(
            "fields",
            json!({
                "name": "price",
                "type": "number",
                "display_name": "Price",
                "description": null,
                "content_type": null,
                "enum_values": null,
                "relations": null,
                "created_at": EXAMPLE_TIMESTAMP,
                "updated_at": EXAMPLE_TIMESTAMP
            }),
            None,
        ),
    }
}

/// The resource↔field binding: per-resource rules layered onto a shared
/// [`fields_entity`] definition.
fn resource_fields_entity() -> Entity {
    Entity {
        key: "resource-fields",
        singular: "resource field",
        note: "POST attaches an existing field definition (created at \
               `/registry/fields`) to the resource in the path. PATCH changes \
               that binding's rules. DELETE detaches it. `{resource}` and \
               `{field}` each accept a UUID or a name.",
        create_schema: json!({
            "type": "object",
            "required": ["field"],
            "properties": {
                "field": { "type": "string", "description": "Field id or name to attach" },
                "required": { "type": "boolean", "default": false },
                "sortable": { "type": "boolean", "default": false },
                "searchable": { "type": "boolean", "default": false },
                "unique": { "type": "boolean", "default": false },
                "default_value": { "description": "Any JSON value; the column default" },
                "validations": { "type": ["array", "null"], "items": { "type": "object" } },
                "generated_from": { "description": "Generator spec for computed fields" }
            }
        }),
        create_example: json!({
            "field": "price",
            "required": true,
            "sortable": true
        }),
        update_schema: json!({
            "type": "object",
            "properties": {
                "required": { "type": "boolean" },
                "sortable": { "type": "boolean" },
                "searchable": { "type": "boolean" },
                "unique": { "type": "boolean" },
                "default_value": {},
                "validations": { "type": ["array", "null"], "items": { "type": "object" } },
                "generated_from": {}
            }
        }),
        update_example: json!({ "searchable": true }),
        resource_schema: resource_object_schema(
            "resource-fields",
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
            Some(resource_and_field_relationship_schema()),
        ),
        resource_example: resource_object_example(
            "resource-fields",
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
            Some(resource_and_field_relationship_example()),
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
        note: "These endpoints manage the webhook configuration rows; \
               deliveries themselves are dispatched asynchronously by the \
               job queue when matching events fire.",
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

fn admin_security() -> Value {
    json!([{ "BearerAuth": [] }])
}

/// `{ data: <resource> }`.
fn single_schema(resource: &Value) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": { "data": resource }
    })
}

/// `{ data: [<resource>] }`.
fn collection_schema(resource: &Value) -> Value {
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

/// `relationships` sub-schema for a resource↔field binding: points at both
/// the resource and the field definition it binds.
fn resource_and_field_relationship_schema() -> Value {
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
            },
            "field": {
                "type": "object",
                "properties": {
                    "data": {
                        "type": "object",
                        "properties": {
                            "type": { "type": "string", "const": "fields" },
                            "id": { "type": "string", "format": "uuid" }
                        }
                    }
                }
            }
        }
    })
}

fn resource_and_field_relationship_example() -> Value {
    json!({
        "resource": { "data": { "type": "resources", "id": EXAMPLE_RESOURCE_ID } },
        "field": { "data": { "type": "fields", "id": EXAMPLE_FIELD_ID } }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_spec;

    /// Every registry path key and its verbs, as emitted by
    /// `add_registry_paths`.
    const EXPECTED: &[(&str, &[&str])] = &[
        ("/registry/resources", &["get", "post"]),
        ("/registry/resources/{id}", &["get", "patch", "delete"]),
        ("/registry/fields", &["get", "post"]),
        ("/registry/fields/{id}", &["get", "patch", "delete"]),
        ("/registry/permissions", &["get", "post"]),
        ("/registry/permissions/{id}", &["get", "patch", "delete"]),
        ("/registry/webhooks", &["get", "post"]),
        ("/registry/webhooks/{id}", &["get", "patch", "delete"]),
        ("/registry/resources/{resource}/fields", &["get", "post"]),
        (
            "/registry/resources/{resource}/fields/{field}",
            &["get", "patch", "delete"],
        ),
        ("/registry/ledger", &["get"]),
        ("/registry/ledger/{id}", &["get"]),
    ];

    #[test]
    fn registry_paths_present_only_when_opted_in() {
        let off = build_spec(&[], &[], &[], false);
        assert!(
            off["paths"]["/registry/resources"].is_null(),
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
        let body = &spec["paths"]["/registry/fields"]["post"]["requestBody"];
        let content = &body["content"][schemas::JSON_MEDIA_TYPE];
        let required: Vec<&str> = content["schema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(required, vec!["name", "type"]);
        assert_eq!(content["example"]["type"].as_str(), Some("number"));
    }

    #[test]
    fn responses_embed_jsonapi_examples() {
        let spec = build_spec(&[], &[], &[], true);

        let created = &spec["paths"]["/registry/resources"]["post"]["responses"]["201"];
        let example = &created["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert_eq!(example["data"]["type"].as_str(), Some("resources"));
        assert_eq!(
            example["data"]["attributes"]["name"].as_str(),
            Some("products")
        );

        let listed = &spec["paths"]["/registry/permissions"]["get"]["responses"]["200"];
        let example = &listed["content"][schemas::JSONAPI_MEDIA_TYPE]["example"];
        assert!(example["data"].as_array().is_some());

        // Webhooks never expose the signing secret.
        let hook = &spec["paths"]["/registry/webhooks"]["get"]["responses"]["200"]["content"]
            [schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
        assert!(hook["attributes"]["secret"].is_null());
    }

    #[test]
    fn delete_is_no_content() {
        let spec = build_spec(&[], &[], &[], true);
        let del = &spec["paths"]["/registry/resources/{id}"]["delete"];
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
    fn webhook_note_explains_async_delivery() {
        let spec = build_spec(&[], &[], &[], true);
        let desc = spec["paths"]["/registry/webhooks"]["post"]["description"]
            .as_str()
            .unwrap();
        assert!(desc.contains("dispatched asynchronously"));
    }

    #[test]
    fn permissions_carry_resource_relationship() {
        let spec = build_spec(&[], &[], &[], true);
        let example = &spec["paths"]["/registry/permissions"]["get"]["responses"]["200"]["content"]
            [schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
        assert_eq!(
            example["relationships"]["resource"]["data"]["type"].as_str(),
            Some("resources"),
        );
    }

    #[test]
    fn field_definitions_carry_no_binding_relationship() {
        // Fields are reusable across resources, so a definition has no
        // `resource` relationship — only a binding does.
        let spec = build_spec(&[], &[], &[], true);
        let example = &spec["paths"]["/registry/fields"]["get"]["responses"]["200"]["content"]
            [schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
        assert!(example["relationships"].is_null());
    }

    #[test]
    fn resource_fields_carry_resource_and_field_relationships() {
        let spec = build_spec(&[], &[], &[], true);
        let example = &spec["paths"]["/registry/resources/{resource}/fields"]["get"]["responses"]["200"]
            ["content"][schemas::JSONAPI_MEDIA_TYPE]["example"]["data"][0];
        assert_eq!(
            example["relationships"]["resource"]["data"]["type"].as_str(),
            Some("resources")
        );
        assert_eq!(
            example["relationships"]["field"]["data"]["type"].as_str(),
            Some("fields")
        );
    }
}
