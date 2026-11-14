//! Pure `OpenAPI` 3.1 generator: `(resources, fields, permissions)` → JSON.
//!
//! No DB, no Axum types — just `serde_json::Value`, so most of it is unit-testable.

use std::collections::{BTreeSet, HashMap};

use kernel::db::{Cardinality, PermissionRow, ResourceField, ResourceRow};
use serde_json::{Map, Value, json};

use crate::schemas;
use crate::schemas::id_path_parameter;

const OPENAPI_VERSION: &str = "3.1.0";

/// Build the full `OpenAPI` document. When `include_registry` is true, append
/// the `/registry/*` paths (admin-only) so the spec exposes registry
/// management alongside resource access.
pub fn build_spec(
    resources: &[ResourceRow],
    fields: &[ResourceField],
    permissions: &[PermissionRow],
    include_registry: bool,
) -> Value {
    let by_resource = group_by_resource(resources, fields, permissions);

    let mut paths = Map::new();
    for (resource, fields, permissions) in by_resource {
        if !resource.enabled {
            continue;
        }
        add_resource_paths(&mut paths, resource, &fields, &permissions);
    }

    if include_registry {
        crate::metadata::add_registry_paths(&mut paths);
    }

    // Resource MCP (`/v1/mcp`) and Admin MCP (`/mcp`) are part of the default
    // server. A resource literally named `mcp` loses every `/v1/mcp*` path
    // here — `nest_service("/mcp")` under `/v1` owns the whole prefix, so
    // leftover `/{id}` and `/import` would not match the running server.
    crate::mcp::add_mcp_paths(&mut paths);

    // Auth is mounted unconditionally by the api crate, so always in the spec.
    crate::auth::add_auth_paths(&mut paths);

    // Likewise the control plane's `whoami`. Its dev-only sibling is
    // deliberately absent — see `crate::admin`.
    crate::admin::add_admin_paths(&mut paths);

    json!({
        "openapi": OPENAPI_VERSION,
        "info": info(),
        "servers": [{ "url": "/" }],
        "paths": Value::Object(paths),
        "components": schemas::components(),
    })
}

fn info() -> Value {
    json!({
        "title": "Charter",
        "version": env!("CARGO_PKG_VERSION"),
        "description": info_description(),
    })
}

const fn info_description() -> &'static str {
    "Auto-generated documentation. Paths under \
     `/v1/{resource}` are derived from the live registry tables."
}

type ResourceEntry<'a> = (
    &'a ResourceRow,
    Vec<&'a ResourceField>,
    Vec<&'a PermissionRow>,
);

fn group_by_resource<'a>(
    resources: &'a [ResourceRow],
    fields: &'a [ResourceField],
    permissions: &'a [PermissionRow],
) -> Vec<ResourceEntry<'a>> {
    let mut out: Vec<ResourceEntry<'a>> = resources
        .iter()
        .map(|r| (r, Vec::new(), Vec::new()))
        .collect();

    // Avoids an O(resources) rescan per field/permission; build_spec runs on
    // every /openapi.json request and /docs/* page render.
    let index: HashMap<_, usize> = out
        .iter()
        .enumerate()
        .map(|(i, (r, _, _))| (r.id, i))
        .collect();

    for field in fields {
        if let Some(&i) = index.get(&field.resource_id) {
            out[i].1.push(field);
        }
    }
    for perm in permissions {
        if let Some(&i) = index.get(&perm.resource_id) {
            out[i].2.push(perm);
        }
    }
    // Alphabetical order keeps the generated spec reproducible.
    out.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    out
}

fn add_resource_paths(
    paths: &mut Map<String, Value>,
    resource: &ResourceRow,
    fields: &[&ResourceField],
    permissions: &[&PermissionRow],
) {
    let name = resource.name.as_str();
    let tag = name.to_owned();

    // GET always present; POST only when a role has `create`.
    let has_create = permissions.iter().any(|p| p.action == "create");
    let has_import = permissions.iter().any(|p| p.action == "import");
    let writable = !resource.read_only;

    let mut collection_ops = Map::new();
    collection_ops.insert(
        "get".to_owned(),
        list_operation(name, &tag, fields, resource),
    );
    if writable && has_create {
        collection_ops.insert(
            "post".to_owned(),
            create_operation(name, &tag, fields, resource),
        );
    }
    paths.insert(format!("/v1/{name}"), Value::Object(collection_ops));

    // Same gating as the collection path: GET always, PUT/PATCH/DELETE only
    // when a role has the matching permission and the resource is writable.
    let has_update = permissions.iter().any(|p| p.action == "update");
    let has_delete = permissions.iter().any(|p| p.action == "delete");
    let mut item_ops = Map::new();
    item_ops.insert("get".to_owned(), show_operation(name, &tag, fields));
    if writable && has_update {
        item_ops.insert("put".to_owned(), replace_operation(name, &tag, fields));
        item_ops.insert("patch".to_owned(), update_operation(name, &tag, fields));
    }
    if writable && has_delete {
        item_ops.insert("delete".to_owned(), delete_operation(name, &tag));
    }
    paths.insert(format!("/v1/{name}/{{id}}"), Value::Object(item_ops));

    // Only when a role has `import`.
    if writable && has_import {
        let mut import_ops = Map::new();
        import_ops.insert("post".to_owned(), import_operation(name, &tag));
        paths.insert(format!("/v1/{name}/import"), Value::Object(import_ops));
    }
}

fn list_operation(
    resource_name: &str,
    tag: &str,
    fields: &[&ResourceField],
    resource: &ResourceRow,
) -> Value {
    let mut parameters = list_query_parameters(fields);
    parameters.insert(0, accept_parameter());
    json!({
        "summary": format!("List {resource_name}"),
        "description": format!(
            "{} With `Accept: text/event-stream`, the same path opens a \
             Server-Sent Events stream: a `snapshot` event with this JSON:API \
             collection, then `{resource}.created|updated|replaced|deleted` \
             lifecycle events (same payload shape as webhooks).",
            list_description(resource_name, resource),
            resource = resource_name
        ),
        "tags": [tag],
        "parameters": parameters,
        "responses": {
            "200": {
                "description": "JSON:API collection, or an SSE stream when Accept prefers \
                     text/event-stream",
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": collection_response_schema(resource_name, fields)
                    },
                    "text/event-stream": {
                        "schema": { "type": "string", "format": "binary" },
                        "examples": {
                            "sse": {
                                "summary": "Snapshot then lifecycle events",
                                "value": format!(
                                    "event: snapshot\ndata: {{\"data\":[]}}\n\n\
                                     event: {resource_name}.created\ndata: {{\"event\":\"{resource_name}.created\"}}\n\n"
                                )
                            }
                        }
                    }
                }
            },
            "400": error_ref("Invalid query parameters"),
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to read this resource"),
        }
    })
}

fn show_operation(resource_name: &str, tag: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "summary": format!("Fetch a single {resource_name} by id"),
        "description": format!(
            "Fetch one {resource_name}. With `Accept: text/event-stream`, opens \
             a Server-Sent Events stream for that id: a `snapshot` event with \
             the JSON:API resource, then lifecycle events for the same record."
        ),
        "tags": [tag],
        "parameters": [
            accept_parameter(),
            id_path_parameter(),
            include_parameter(fields),
        ],
        "responses": {
            "200": {
                "description": "JSON:API resource, or an SSE stream when Accept prefers \
                     text/event-stream",
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": single_response_schema(resource_name, fields)
                    },
                    "text/event-stream": {
                        "schema": { "type": "string", "format": "binary" }
                    }
                }
            },
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to read this resource"),
            "404": error_ref("No record with this id"),
        }
    })
}

fn accept_parameter() -> Value {
    json!({
        "name": "Accept",
        "in": "header",
        "required": false,
        "description": "Omit or send `application/vnd.api+json` for a JSON:API \
            document. Send `text/event-stream` (or prefer it via `q`) for a \
            Server-Sent Events stream on the same path.",
        "schema": {
            "type": "string",
            "enum": [
                "application/vnd.api+json",
                "text/event-stream"
            ]
        }
    })
}

fn create_operation(
    resource_name: &str,
    tag: &str,
    fields: &[&ResourceField],
    resource: &ResourceRow,
) -> Value {
    json!({
        "summary": format!("Create a {resource_name}"),
        "description": create_description(resource_name, resource),
        "tags": [tag],
        "requestBody": {
            "required": true,
            "content": {
                schemas::JSONAPI_MEDIA_TYPE: {
                    "schema": create_request_schema(resource_name, fields)
                }
            }
        },
        "responses": {
            "201": {
                "description": format!("The newly-created {resource_name}"),
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": single_response_schema(resource_name, fields)
                    }
                }
            },
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to create this resource"),
            "409": error_ref("`data.type` does not match the URL resource"),
            "422": error_ref("Validation failed"),
        }
    })
}

fn replace_operation(resource_name: &str, tag: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "summary": format!("Replace a {resource_name}"),
        "description": format!(
            "Full replacement of a single {resource_name} (PUT semantics): the \
             request must carry the complete attribute set, and any required \
             attribute that is omitted fails validation.{}",
            write_response_shape()
        ),
        "tags": [tag],
        "parameters": [id_path_parameter()],
        "requestBody": {
            "required": true,
            "content": {
                schemas::JSONAPI_MEDIA_TYPE: {
                    "schema": create_request_schema(resource_name, fields)
                }
            }
        },
        "responses": {
            "200": {
                "description": format!("The updated {resource_name}"),
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": single_response_schema(resource_name, fields)
                    }
                }
            },
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to update this resource"),
            "404": error_ref("No record with this id"),
            "409": error_ref("`data.type` does not match the URL resource"),
            "422": error_ref("Validation failed"),
        }
    })
}

fn update_operation(resource_name: &str, tag: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "summary": format!("Update a {resource_name}"),
        "description": format!(
            "Partial update of a single {resource_name} (PATCH semantics): only \
             the attributes present in the request body are changed; omitted \
             attributes are left untouched. Unknown attribute keys are rejected \
             as `unknown_field`.{}",
            write_response_shape()
        ),
        "tags": [tag],
        "parameters": [id_path_parameter()],
        "requestBody": {
            "required": true,
            "content": {
                schemas::JSONAPI_MEDIA_TYPE: {
                    "schema": patch_request_schema(resource_name, fields)
                }
            }
        },
        "responses": {
            "200": {
                "description": format!("The updated {resource_name}"),
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": single_response_schema(resource_name, fields)
                    }
                }
            },
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to update this resource"),
            "404": error_ref("No record with this id"),
            "409": error_ref("`data.type` does not match the URL resource"),
            "422": error_ref("Validation failed"),
        }
    })
}

fn delete_operation(resource_name: &str, tag: &str) -> Value {
    json!({
        "summary": format!("Delete a {resource_name}"),
        "description": format!(
            "Soft-delete a single {resource_name}; subsequent reads return 404."
        ),
        "tags": [tag],
        "parameters": [id_path_parameter()],
        "responses": {
            "204": { "description": format!("The {resource_name} was deleted") },
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to delete this resource"),
            "404": error_ref("No record with this id"),
        }
    })
}

fn import_operation(resource_name: &str, tag: &str) -> Value {
    json!({
        "summary": format!("Bulk-import {resource_name} from CSV"),
        "description": "Two-phase import: `?action=preview` parses and validates \
            the CSV synchronously and returns a structured report; \
            `?action=import` stages the rows in `csv_imports`/`csv_import_rows` \
            and dispatches an async job batch (one job per ten rows).",
        "tags": [tag],
        "parameters": [{
            "name": "action",
            "in": "query",
            "required": true,
            "schema": {
                "type": "string",
                "enum": ["preview", "import"]
            }
        }],
        "requestBody": {
            "required": true,
            "content": {
                "text/csv": {
                    "schema": { "type": "string" }
                }
            }
        },
        "responses": {
            "200": {
                "description": "Preview report (when `action=preview`). No rows are \
                    staged; the report describes how the CSV columns map onto the \
                    resource's writable fields and which rows would fail.",
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": import_preview_response_schema(resource_name)
                    }
                }
            },
            "202": {
                "description": "Import batch accepted (when `action=import`). Every \
                    row validated, was staged in `csv_imports`/`csv_import_rows`, and \
                    an async job batch was dispatched; the body carries the import id \
                    and batch tracking links.",
                "content": {
                    schemas::JSONAPI_MEDIA_TYPE: {
                        "schema": import_accepted_response_schema()
                    }
                }
            },
            "400": error_ref("Invalid action or CSV"),
            "401": error_ref("Authentication required"),
            "403": error_ref("Caller is not permitted to import this resource"),
            "422": error_ref("One or more rows failed validation"),
        }
    })
}

/// Response body for `POST /v1/{resource}/import?action=preview` (200).
/// Mirrors `preview_response` in `crates/server/src/handlers/records.rs` — keep in sync.
fn import_preview_response_schema(resource_name: &str) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": ["type", "id", "attributes"],
                "properties": {
                    "type": { "type": "string", "const": "csv_import_preview" },
                    "id": {
                        "type": "string",
                        "const": resource_name,
                        "description": "Echoes the target resource name from the URL."
                    },
                    "attributes": {
                        "type": "object",
                        "required": [
                            "mapping",
                            "unknown_headers",
                            "missing_required",
                            "type_mismatches",
                            "total_rows"
                        ],
                        "properties": {
                            "mapping": {
                                "type": "array",
                                "description": "One entry per CSV header, in column order.",
                                "items": import_column_mapping_schema()
                            },
                            "unknown_headers": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Headers that match no writable field; \
                                    silently dropped on import."
                            },
                            "missing_required": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Required fields absent from the CSV \
                                    header row; an import would fail validation."
                            },
                            "type_mismatches": {
                                "type": "array",
                                "description": "First coercion failure sampled per \
                                    column (at most one entry per column).",
                                "items": import_type_mismatch_schema()
                            },
                            "total_rows": {
                                "type": "integer",
                                "format": "int64",
                                "minimum": 0,
                                "description": "Data rows parsed from the CSV \
                                    (excludes the header row)."
                            }
                        }
                    }
                }
            }
        }
    })
}

/// One `mapping[]` entry. `field` and the metadata fields are `null` when the
/// header matches no field the caller can write.
fn import_column_mapping_schema() -> Value {
    json!({
        "type": "object",
        "required": [
            "header",
            "field",
            "field_type",
            "required",
            "sortable",
            "searchable",
            "unique",
            "display_name",
            "description",
            "content_type"
        ],
        "properties": {
            "header": { "type": "string", "description": "The CSV column header." },
            "field": {
                "type": ["string", "null"],
                "description": "Matched field name, or null for an unmapped column."
            },
            "field_type": {
                "type": ["string", "null"],
                "description": "The matched field's declared type."
            },
            "required": { "type": ["boolean", "null"] },
            "sortable": { "type": ["boolean", "null"] },
            "searchable": { "type": ["boolean", "null"] },
            "unique": { "type": ["boolean", "null"] },
            "display_name": { "type": ["string", "null"] },
            "description": { "type": ["string", "null"] },
            "content_type": { "type": ["string", "null"] }
        }
    })
}

/// One `type_mismatches[]` entry: the first cell in a column that failed to
/// coerce to the mapped field's type.
fn import_type_mismatch_schema() -> Value {
    json!({
        "type": "object",
        "required": ["header", "expected", "sample_row", "sample_value"],
        "properties": {
            "header": { "type": "string", "description": "The offending column header." },
            "expected": {
                "type": "string",
                "description": "Field type the value failed to coerce into."
            },
            "sample_row": {
                "type": "integer",
                "format": "int64",
                "minimum": 0,
                "description": "Zero-based index of the first row whose value failed."
            },
            "sample_value": {
                "type": "string",
                "description": "The raw cell value that failed coercion."
            }
        }
    })
}

/// Response body for `POST /v1/{resource}/import?action=import` (202).
/// Mirrors `import_accepted_response` in `crates/server/src/handlers/records.rs` — keep in sync.
fn import_accepted_response_schema() -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": ["type", "id", "attributes"],
                "properties": {
                    "type": { "type": "string", "const": "csv_import" },
                    "id": {
                        "type": "string",
                        "format": "uuid",
                        "description": "The `csv_imports` row id tracking this import."
                    },
                    "attributes": {
                        "type": "object",
                        "required": [
                            "batch_id",
                            "total_rows",
                            "batch_count",
                            "rows_per_job",
                            "status"
                        ],
                        "properties": {
                            "batch_id": {
                                "type": "string",
                                "format": "uuid",
                                "description": "The dispatched job batch id."
                            },
                            "total_rows": {
                                "type": "integer",
                                "format": "int32",
                                "minimum": 0,
                                "description": "Validated rows staged for insertion."
                            },
                            "batch_count": {
                                "type": "integer",
                                "format": "int64",
                                "minimum": 0,
                                "description": "Jobs in the batch \
                                    (`ceil(total_rows / rows_per_job)`)."
                            },
                            "rows_per_job": {
                                "type": "integer",
                                "format": "int64",
                                "description": "Rows each job inserts (fixed at dispatch)."
                            },
                            "status": {
                                "type": "string",
                                "enum": ["pending"],
                                "description": "Always `pending` at dispatch; poll the \
                                    import record for progress."
                            }
                        }
                    }
                }
            }
        }
    })
}

fn list_query_parameters(fields: &[&ResourceField]) -> Vec<Value> {
    let mut params = vec![
        json!({
            "name": "_limit",
            "in": "query",
            "required": false,
            "schema": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 }
        }),
        json!({
            "name": "_offset",
            "in": "query",
            "required": false,
            "schema": { "type": "integer", "minimum": 0, "default": 0 }
        }),
        json!({
            "name": "_sort",
            "in": "query",
            "required": false,
            "description": "Field name to sort by; prefix with `-` for descending",
            "schema": sort_schema(fields)
        }),
        json!({
            "name": "fields",
            "in": "query",
            "required": false,
            "description": "Comma-separated field projection",
            "schema": { "type": "string" }
        }),
    ];

    if fields.iter().any(|f| f.field_type == "relation") {
        params.push(include_parameter(fields));
    }

    // Sorted by field name + op for stable, reproducible ordering.
    let mut filter_params: Vec<Value> = Vec::new();
    for field in fields {
        for op in operators_for(field) {
            filter_params.push(json!({
                "name": format!("{}__{op}", field.name),
                "in": "query",
                "required": false,
                "description": filter_description(field, op),
                "schema": filter_schema(field, op)
            }));
        }
    }
    filter_params.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    params.extend(filter_params);
    params
}

fn sort_schema(fields: &[&ResourceField]) -> Value {
    let sortable: BTreeSet<String> = fields
        .iter()
        .filter(|f| f.sortable)
        .flat_map(|f| [f.name.clone(), format!("-{}", f.name)])
        .collect();
    if sortable.is_empty() {
        return json!({ "type": "string" });
    }
    json!({ "type": "string", "enum": sortable.into_iter().collect::<Vec<_>>() })
}

fn include_parameter(fields: &[&ResourceField]) -> Value {
    // Prefer `relations.name` when set — that's the canonical `?include=` path.
    let relations: BTreeSet<String> = fields
        .iter()
        .filter(|f| f.field_type == "relation")
        .map(|f| {
            f.relation()
                .and_then(|rel| rel.name)
                .unwrap_or_else(|| f.name.clone())
        })
        .collect();
    let schema = json!({
        "type": "string",
        "description": "Comma-separated relation paths to sideload (depth up to 3). A dotted path under a to-many relation is rejected. The response then adds `relationships` and `included`."
    });
    let mut param = json!({
        "name": "include",
        "in": "query",
        "required": false,
        "schema": schema,
    });
    if !relations.is_empty() {
        let example_value = relations.into_iter().collect::<Vec<_>>().join(",");
        if let Value::Object(map) = &mut param {
            map.insert(
                "examples".to_owned(),
                json!({ "default": { "value": example_value } }),
            );
        }
    }
    param
}

/// Filter operators for a field. `kernel::db::DbFilterOp` is the source of truth for
/// the vocabulary; mirrors `parse_op` in `crates/db/src/list_query.rs`.
fn operators_for(field: &ResourceField) -> Vec<&'static str> {
    let mut ops = kernel::db::DbFilterOp::BASE.to_vec();
    if field.searchable && matches!(field.field_type.as_str(), "string" | "text") {
        ops.extend_from_slice(kernel::db::DbFilterOp::TEXT_EXTRAS);
    }
    ops
}

fn filter_description(field: &ResourceField, op: &str) -> String {
    format!("Filter `{}` by `{op}`", field.name)
}

fn filter_schema(field: &ResourceField, op: &str) -> Value {
    match op {
        "is_null" | "is_not_null" => json!({ "type": "boolean" }),
        "in" | "nin" => json!({
            "type": "string",
            "description": "JSON array of values matching the field type"
        }),
        _ => attribute_schema(field, AttributeContext::Filter),
    }
}

fn collection_response_schema(resource_name: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "type": "object",
        "required": ["data", "meta"],
        "properties": {
            "data": {
                "type": "array",
                "items": resource_object_schema(resource_name, fields)
            },
            "meta": collection_meta_schema(),
            "included": {
                "type": "array",
                "items": { "type": "object" }
            }
        }
    })
}

fn collection_meta_schema() -> Value {
    json!({
        "type": "object",
        "required": ["limit", "offset", "total", "pages", "currentPage"],
        "properties": {
            "limit": {
                "type": "integer",
                "format": "int64",
                "description": "The `_limit` applied to this response (default 100, max 1000)."
            },
            "offset": {
                "type": "integer",
                "format": "int64",
                "description": "The `_offset` applied to this response."
            },
            "total": {
                "type": "integer",
                "format": "int64",
                "description": "Total rows matching the request's filters, ignoring `_limit`/`_offset`."
            },
            "pages": {
                "type": "integer",
                "format": "int64",
                "description": "Total pages (`ceil(total / limit)`); always at least 1."
            },
            "currentPage": {
                "type": "integer",
                "format": "int64",
                "description": "1-based index of the current page (`offset / limit + 1`)."
            }
        }
    })
}

fn single_response_schema(resource_name: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": resource_object_schema(resource_name, fields),
            "included": {
                "type": "array",
                "items": { "type": "object" }
            }
        }
    })
}

fn create_request_schema(resource_name: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": ["type", "attributes"],
                "properties": {
                    "type": { "type": "string", "const": resource_name },
                    "attributes": attributes_schema(fields, AttributeContext::Request)
                }
            }
        }
    })
}

fn patch_request_schema(resource_name: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "const": resource_name },
                    "attributes": attributes_schema(fields, AttributeContext::PartialRequest)
                }
            }
        }
    })
}

fn resource_object_schema(resource_name: &str, fields: &[&ResourceField]) -> Value {
    json!({
        "type": "object",
        "required": ["type", "id", "attributes"],
        "properties": {
            "type": { "type": "string", "const": resource_name },
            "id": { "type": "string", "format": "uuid" },
            "attributes": attributes_schema(fields, AttributeContext::Response),
            "relationships": { "type": "object" }
        }
    })
}

/// Which schema variant to build: create/replace request, PATCH request
/// (same fields, none required), or response (adds server-managed timestamps).
#[derive(Clone, Copy)]
enum AttributeContext {
    Request,
    PartialRequest,
    Response,
    Filter,
}

fn attributes_schema(fields: &[&ResourceField], context: AttributeContext) -> Value {
    let mut properties = Map::new();
    let mut required: Vec<Value> = Vec::new();
    for field in fields {
        properties.insert(field.name.clone(), attribute_schema(field, context));
        if matches!(context, AttributeContext::Request) && field.required && !has_default(field) {
            required.push(Value::String(field.name.clone()));
        }
    }
    if matches!(context, AttributeContext::Response) {
        properties.insert(
            "created_at".to_owned(),
            json!({ "type": "string", "format": "date-time" }),
        );
        properties.insert(
            "updated_at".to_owned(),
            json!({ "type": "string", "format": "date-time" }),
        );
    }

    let mut schema = Map::new();
    schema.insert("type".to_owned(), Value::String("object".to_owned()));
    schema.insert("properties".to_owned(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".to_owned(), Value::Array(required));
    }
    Value::Object(schema)
}

/// Map a single field to its JSON Schema; also used for filter parameters.
fn attribute_schema(field: &ResourceField, context: AttributeContext) -> Value {
    let mut schema = base_schema_for_type(field);
    apply_declared_validations(&mut schema, field);
    if matches!(
        context,
        AttributeContext::Request | AttributeContext::PartialRequest | AttributeContext::Response
    ) {
        if let Some(default) = field.default_value.as_ref() {
            if !default.is_null() {
                if let Value::Object(map) = &mut schema {
                    map.insert("default".to_owned(), default.clone());
                }
            }
        }
        if let Some(desc) = field.description.as_ref() {
            if let Value::Object(map) = &mut schema {
                map.insert("description".to_owned(), Value::String(desc.clone()));
            }
        }
        apply_relation_metadata(&mut schema, field);
    }
    schema
}

fn base_schema_for_type(field: &ResourceField) -> Value {
    match field.field_type.as_str() {
        "string" => json!({ "type": "string", "maxLength": 255 }),
        "text" => json!({ "type": "string", "maxLength": 65_536 }),
        "number" => json!({ "type": "number" }),
        "boolean" => json!({ "type": "boolean" }),
        "datetime" | "timestamp" => json!({ "type": "string", "format": "date-time" }),
        "uuid" | "relation" => json!({ "type": "string", "format": "uuid" }),
        "enum" => {
            let values: Vec<Value> = field
                .enum_values
                .as_ref()
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            json!({ "type": "string", "enum": values })
        }
        "json" => json!({}),
        other => json!({ "type": "string", "x-charter-unknown-type": other }),
    }
}

/// Attach `x-charter-relation` and a default description when the field is a
/// parsed relation. A caller-supplied `description` is left alone.
fn apply_relation_metadata(schema: &mut Value, field: &ResourceField) {
    let Some(rel) = field.relation() else {
        return;
    };
    let cardinality = cardinality_label(&rel.cardinality);
    let include_as = rel.name.as_deref().unwrap_or(field.name.as_str());
    let mut extension = Map::new();
    extension.insert("resource".to_owned(), Value::String(rel.resource.clone()));
    extension.insert("field".to_owned(), Value::String(rel.field.clone()));
    extension.insert("type".to_owned(), Value::String(cardinality.to_owned()));
    if let Some(name) = &rel.name {
        extension.insert("name".to_owned(), Value::String(name.clone()));
    }
    let Value::Object(map) = schema else {
        return;
    };
    if rel.cardinality.is_to_many() {
        map.insert("type".to_owned(), Value::String("array".to_owned()));
        map.remove("format");
        map.insert(
            "items".to_owned(),
            json!({ "type": "string", "format": "uuid" }),
        );
    }
    map.insert("x-charter-relation".to_owned(), Value::Object(extension));
    map.entry("description".to_owned()).or_insert_with(|| {
        Value::String(relation_description(
            &rel.resource,
            cardinality,
            include_as,
            rel.cardinality.is_to_many(),
        ))
    });
}

fn relation_description(
    resource: &str,
    cardinality: &str,
    include_as: &str,
    to_many: bool,
) -> String {
    if to_many {
        format!(
            "Array of related `{resource}` ids ({cardinality}). Create, replace, update, and get return this array in `attributes`, empty when none are visible. Pass `?include={include_as}` on GET for `relationships` and `included`."
        )
    } else {
        format!(
            "UUID of the related `{resource}` row ({cardinality}). Create, replace, update, and get return this id in `attributes`. Pass `?include={include_as}` on GET for `relationships` and `included`."
        )
    }
}

fn cardinality_label(cardinality: &Cardinality) -> &str {
    cardinality.as_str()
}

/// Sentence appended to create, replace, and update descriptions.
const fn write_response_shape() -> &'static str {
    " The response returns the saved resource. Many-to-one and one-to-one relations are one UUID in `attributes`. One-to-many and many-to-many relations are an array of UUIDs there, empty when none are visible. This response has no `relationships` or `included`. Pass `?include=` on GET to receive those."
}

/// Translate the per-field `validations` array into JSON Schema constraints.
/// The `integer` rule promotes `type: number` to `type: integer`.
fn apply_declared_validations(schema: &mut Value, field: &ResourceField) {
    let Some(rules) = field.validations.as_ref().and_then(Value::as_array) else {
        return;
    };
    let Value::Object(map) = schema else {
        return;
    };
    for rule in rules {
        let Some(obj) = rule.as_object() else {
            continue;
        };
        let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
            continue;
        };
        match rule_name {
            "minLength" | "min_length" => {
                if let Some(n) = obj.get("value").and_then(Value::as_u64) {
                    map.insert("minLength".to_owned(), Value::from(n));
                }
            }
            "maxLength" | "max_length" => {
                if let Some(n) = obj.get("value").and_then(Value::as_u64) {
                    map.insert("maxLength".to_owned(), Value::from(n));
                }
            }
            "min" | "minValue" | "min_value" => {
                if let Some(n) = obj.get("value").and_then(Value::as_f64) {
                    map.insert("minimum".to_owned(), Value::from(n));
                }
            }
            "max" | "maxValue" | "max_value" => {
                if let Some(n) = obj.get("value").and_then(Value::as_f64) {
                    map.insert("maximum".to_owned(), Value::from(n));
                }
            }
            "pattern" | "regex" => {
                if let Some(p) = obj
                    .get("pattern")
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("value").and_then(Value::as_str))
                {
                    map.insert("pattern".to_owned(), Value::String(p.to_owned()));
                }
            }
            // Only applies when the base type is `number`; leave others alone.
            "integer" if map.get("type").and_then(Value::as_str) == Some("number") => {
                map.insert("type".to_owned(), Value::String("integer".to_owned()));
            }
            _ => {}
        }
    }
}

const fn has_default(field: &ResourceField) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn list_description(resource_name: &str, resource: &ResourceRow) -> String {
    if resource.allow_anonymous_access {
        format!(
            "List {resource_name} records. Public reads are permitted; the response \
             is projected to the role-allowed field set."
        )
    } else {
        format!(
            "List {resource_name} records. Requires an authenticated caller; the \
             response is projected to the role-allowed field set."
        )
    }
}

fn create_description(resource_name: &str, resource: &ResourceRow) -> String {
    let mut text = format!(
        "Create a single {resource_name}. Body follows the JSON:API resource \
         object envelope: `{{ data: {{ type: \"{resource_name}\", attributes: {{...}} }} }}`. \
         Attributes are validated against the registry definition; unknown \
         attribute keys are rejected as `unknown_field`.{}",
        write_response_shape()
    );
    if resource.read_only {
        text.push_str(
            " *(This resource is marked read-only; this endpoint is \
            disabled.)*",
        );
    }
    text
}

use crate::schemas::error_response as error_ref;

// The `/registry/*` registry routes (admin-only, opt-in via
// `?registry=true`) are generated by [`crate::metadata::add_registry_paths`].

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use kernel::db::{PermissionRow, ResourceField, ResourceRow};
    use uuid::Uuid;

    fn resource(name: &str, enabled: bool, read_only: bool) -> ResourceRow {
        ResourceRow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            enabled,
            read_only,
            allow_anonymous_access: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn field(resource_id: Uuid, name: &str, field_type: &str) -> ResourceField {
        ResourceField {
            id: Uuid::new_v4(),
            field_id: Uuid::new_v4(),
            resource_id,
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn permission(resource_id: Uuid, role: &str, action: &str) -> PermissionRow {
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id,
            role: role.to_owned(),
            action: action.to_owned(),
            fields: json!([]),
            filters: None,
            checks: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn disabled_resources_are_omitted() {
        // `/api/auth/*` and Resource MCP at `/v1/mcp` are always present.
        // A disabled resource must not add its own `/v1/{name}` paths.
        let r = resource("disabled_thing", false, false);
        let spec = build_spec(&[r], &[], &[], false);
        assert!(
            !spec["paths"]
                .as_object()
                .unwrap()
                .keys()
                .any(|k| { k.starts_with("/v1/") && k != "/v1/mcp" })
        );
    }

    #[test]
    fn read_only_resource_has_no_post() {
        let r = resource("things", true, true);
        let p = permission(r.id, "agent", "create");
        let spec = build_spec(&[r], &[], &[p], false);
        let path = &spec["paths"]["/v1/things"];
        assert!(path["get"].is_object());
        assert!(
            path["post"].is_null(),
            "read_only resource must not expose POST"
        );
    }

    #[test]
    fn import_path_appears_only_with_import_permission() {
        let r = resource("things", true, false);
        let p = permission(r.id, "agent", "import");
        let spec = build_spec(&[r], &[], &[p], false);
        assert!(spec["paths"]["/v1/things/import"]["post"].is_object());

        let r2 = resource("other", true, false);
        let spec2 = build_spec(&[r2], &[], &[], false);
        assert!(spec2["paths"]["/v1/other/import"].is_null());
    }

    #[test]
    fn import_responses_have_defined_schemas() {
        let r = resource("things", true, false);
        let p = permission(r.id, "agent", "import");
        let spec = build_spec(&[r], &[], &[p], false);
        let import = &spec["paths"]["/v1/things/import"]["post"];

        let preview_attrs = &import["responses"]["200"]["content"]["application/vnd.api+json"]["schema"]
            ["properties"]["data"]["properties"]["attributes"];
        let preview_props = preview_attrs["properties"].as_object().unwrap();
        for key in [
            "mapping",
            "unknown_headers",
            "missing_required",
            "type_mismatches",
            "total_rows",
        ] {
            assert!(
                preview_props.contains_key(key),
                "preview attributes must document `{key}`"
            );
        }
        assert_eq!(
            preview_attrs["properties"]["mapping"]["items"]["properties"]["header"]["type"]
                .as_str(),
            Some("string"),
            "each mapping entry documents its CSV header"
        );

        let accepted = &import["responses"]["202"]["content"]["application/vnd.api+json"]["schema"]
            ["properties"]["data"];
        assert_eq!(
            accepted["properties"]["type"]["const"].as_str(),
            Some("csv_import")
        );
        let accepted_attrs = accepted["properties"]["attributes"]["properties"]
            .as_object()
            .unwrap();
        for key in [
            "batch_id",
            "total_rows",
            "batch_count",
            "rows_per_job",
            "status",
        ] {
            assert!(
                accepted_attrs.contains_key(key),
                "import attributes must document `{key}`"
            );
        }
    }

    #[test]
    fn registry_paths_only_when_opted_in() {
        let r = resource("things", true, false);
        let off = build_spec(std::slice::from_ref(&r), &[], &[], false);
        assert!(off["paths"]["/registry/resources"].is_null());
        let on = build_spec(&[r], &[], &[], true);
        assert!(on["paths"]["/registry/resources"]["get"].is_object());
        let security = &on["paths"]["/registry/resources"]["get"]["security"];
        assert!(
            security[0].get("BearerAuth").is_some(),
            "registry ops must require BearerAuth"
        );
    }

    #[test]
    fn item_verbs_track_update_and_delete_permissions() {
        let r = resource("things", true, false);
        let perms = [
            permission(r.id, "agent", "update"),
            permission(r.id, "agent", "delete"),
        ];
        let spec = build_spec(&[r], &[], &perms, false);
        let item = &spec["paths"]["/v1/things/{id}"];
        assert!(item["get"].is_object(), "GET always present");
        assert!(
            item["put"].is_object(),
            "PUT present with update permission"
        );
        assert!(
            item["patch"].is_object(),
            "PATCH present with update permission"
        );
        assert!(
            item["delete"].is_object(),
            "DELETE present with delete permission"
        );
    }

    #[test]
    fn item_verbs_absent_without_write_permissions() {
        let r = resource("things", true, true);
        let p = permission(r.id, "user", "read");
        let spec = build_spec(&[r], &[], &[p], false);
        let item = &spec["paths"]["/v1/things/{id}"];
        assert!(item["get"].is_object(), "GET present");
        assert!(item["put"].is_null(), "no PUT without update permission");
        assert!(
            item["patch"].is_null(),
            "no PATCH without update permission"
        );
        assert!(
            item["delete"].is_null(),
            "no DELETE without delete permission"
        );
    }

    #[test]
    fn patch_body_marks_no_attribute_required() {
        let r = resource("things", true, false);
        let mut f = field(r.id, "title", "string");
        f.required = true;
        let perms = [permission(r.id, "agent", "update")];
        let spec = build_spec(&[r], &[f], &perms, false);
        let attrs = &spec["paths"]["/v1/things/{id}"]["patch"]["requestBody"]["content"]["application/vnd.api+json"]
            ["schema"]["properties"]["data"]["properties"]["attributes"];
        assert!(
            attrs.get("required").is_none(),
            "PATCH attributes must not declare required fields, got {attrs}"
        );
        assert!(
            attrs["properties"]["title"].is_object(),
            "the field still appears as an optional property"
        );
    }

    #[test]
    fn enum_field_emits_enum_schema() {
        let r = resource("things", true, false);
        let mut f = field(r.id, "color", "enum");
        f.required = true;
        f.enum_values = Some(json!(["red", "blue"]));
        let create = permission(r.id, "agent", "create");
        let spec = build_spec(&[r], &[f], &[create], false);
        let attrs = &spec["paths"]["/v1/things"]["post"]["requestBody"]["content"]["application/vnd.api+json"]
            ["schema"]["properties"]["data"]["properties"]["attributes"];
        assert_eq!(
            attrs["properties"]["color"]["type"].as_str(),
            Some("string")
        );
        let enums = attrs["properties"]["color"]["enum"].as_array().unwrap();
        assert_eq!(enums.len(), 2);
        let req = attrs["required"].as_array().unwrap();
        assert!(req.iter().any(|v| v.as_str() == Some("color")));
    }

    #[test]
    fn integer_rule_promotes_number_to_integer() {
        let r = resource("things", true, false);
        let mut f = field(r.id, "count", "number");
        f.validations = Some(json!([{ "rule": "integer" }]));
        let create = permission(r.id, "agent", "create");
        let spec = build_spec(&[r], &[f], &[create], false);
        let attrs = &spec["paths"]["/v1/things"]["post"]["requestBody"]["content"]["application/vnd.api+json"]
            ["schema"]["properties"]["data"]["properties"]["attributes"];
        assert_eq!(
            attrs["properties"]["count"]["type"].as_str(),
            Some("integer")
        );
    }

    // Below: exercise build_spec's pure output directly rather than through
    // a live server (see CLAUDE.md's testing strategy).

    #[test]
    fn envelope_and_resource_paths_present() {
        let resources: Vec<ResourceRow> = ["properties", "favorites", "users"]
            .into_iter()
            .map(|n| resource(n, true, false))
            .collect();
        let spec = build_spec(&resources, &[], &[], false);

        assert_eq!(spec["openapi"].as_str(), Some("3.1.0"));
        assert!(spec["info"].is_object(), "info object must be present");
        assert!(
            spec["info"]["title"].as_str().is_some(),
            "info.title required"
        );
        assert!(
            spec["info"]["version"].as_str().is_some(),
            "info.version required"
        );

        for name in ["properties", "favorites", "users"] {
            assert!(
                spec["paths"][format!("/v1/{name}")].is_object(),
                "expected /v1/{name} path"
            );
            assert!(
                spec["paths"][format!("/v1/{name}/{{id}}")].is_object(),
                "expected /v1/{name}/{{id}} path"
            );
        }
    }

    #[test]
    fn paths_reflect_per_resource_operations() {
        let properties = resource("properties", true, false);
        let favorites = resource("favorites", true, false);
        let users = resource("users", true, true);

        let perms = [
            permission(properties.id, "agent", "create"),
            permission(properties.id, "agent", "import"),
            permission(favorites.id, "user", "create"),
        ];
        let spec = build_spec(&[properties, favorites, users], &[], &perms, false);
        let paths = &spec["paths"];

        // properties: create + import permissions -> POST collection + /import.
        assert!(paths["/v1/properties"]["get"].is_object());
        assert!(paths["/v1/properties"]["post"].is_object());
        assert!(paths["/v1/properties/import"]["post"].is_object());
        assert!(paths["/v1/properties/{id}"]["get"].is_object());

        // favorites: create only, no import -> /import absent.
        assert!(paths["/v1/favorites"]["post"].is_object());
        assert!(
            paths["/v1/favorites/import"].is_null(),
            "favorites has no import permission, /import path should be absent"
        );

        // users: read_only, no create/import permissions.
        assert!(paths["/v1/users"]["get"].is_object());
        assert!(
            paths["/v1/users"]["post"].is_null(),
            "users is read-only; POST must not appear"
        );
        assert!(
            paths["/v1/users/import"].is_null(),
            "users has no import permission"
        );
    }

    /// Path to the `properties` create endpoint's `attributes` subschema,
    /// shared by the four `create_schema_*` tests below.
    fn create_attributes(spec: &Value) -> &Value {
        &spec["paths"]["/v1/properties"]["post"]["requestBody"]["content"]["application/vnd.api+json"]
            ["schema"]["properties"]["data"]["properties"]["attributes"]
    }

    #[test]
    fn create_schema_applies_min_length_from_field_validations() {
        let r = resource("properties", true, false);
        let mut title = field(r.id, "title", "string");
        title.required = true;
        title.validations = Some(json!([{ "rule": "minLength", "value": 3 }]));

        let fields = vec![title];
        let perms = [permission(r.id, "agent", "create")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let attrs = create_attributes(&spec);

        assert_eq!(
            attrs["properties"]["title"]["type"].as_str(),
            Some("string")
        );
        assert_eq!(attrs["properties"]["title"]["minLength"].as_u64(), Some(3));
    }

    #[test]
    fn create_schema_maps_relation_fields_to_a_uuid_string() {
        let r = resource("properties", true, false);
        let mut listed_by = field(r.id, "listed_by", "relation");
        listed_by.required = true;
        listed_by.relations = Some(json!({
            "resource": "users",
            "field": "id",
            "type": "many-to-one",
            "name": "lister",
        }));

        let fields = vec![listed_by];
        let perms = [permission(r.id, "agent", "create")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let attrs = create_attributes(&spec);

        assert_eq!(
            attrs["properties"]["listed_by"]["type"].as_str(),
            Some("string")
        );
        assert_eq!(
            attrs["properties"]["listed_by"]["format"].as_str(),
            Some("uuid")
        );
        assert_eq!(
            attrs["properties"]["listed_by"]["x-charter-relation"]["resource"].as_str(),
            Some("users")
        );
        assert_eq!(
            attrs["properties"]["listed_by"]["x-charter-relation"]["name"].as_str(),
            Some("lister")
        );
        let desc = attrs["properties"]["listed_by"]["description"]
            .as_str()
            .expect("relation description");
        assert!(
            desc.contains("users") && desc.contains("?include=lister"),
            "description should name the target and include path: {desc}"
        );
    }

    #[test]
    fn create_schema_maps_to_many_relations_to_uuid_arrays() {
        let r = resource("properties", true, false);
        let mut tags = field(r.id, "tags", "relation");
        tags.relations = Some(json!({
            "resource": "tags",
            "field": "id",
            "type": "many-to-many",
            "name": "tags",
        }));

        let fields = vec![tags];
        let perms = [permission(r.id, "agent", "create")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let request = &create_attributes(&spec)["properties"]["tags"];
        let response = &spec["paths"]["/v1/properties"]["post"]["responses"]["201"]["content"]["application/vnd.api+json"]
            ["schema"]["properties"]["data"]["properties"]["attributes"]["properties"]["tags"];

        for schema in [request, response] {
            assert_eq!(schema["type"].as_str(), Some("array"));
            assert_eq!(schema["items"]["type"].as_str(), Some("string"));
            assert_eq!(schema["items"]["format"].as_str(), Some("uuid"));
            assert!(schema.get("format").is_none());
        }
        let desc = response["description"]
            .as_str()
            .expect("relation description");
        assert!(
            desc.contains("Array of related `tags` ids") && desc.contains("relationships"),
            "description should describe the array and include: {desc}"
        );
    }

    #[test]
    fn include_parameter_prefers_relation_alias() {
        let r = resource("posts", true, false);
        let mut author_id = field(r.id, "author_id", "relation");
        author_id.relations = Some(json!({
            "resource": "users",
            "field": "id",
            "type": "many-to-one",
            "name": "author",
        }));
        let fields = vec![author_id];
        let perms = [permission(r.id, "agent", "read")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let params = &spec["paths"]["/v1/posts"]["get"]["parameters"];
        let include = params
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "include")
            .expect("include param");
        assert_eq!(
            include["examples"]["default"]["value"].as_str(),
            Some("author")
        );
    }

    #[test]
    fn create_schema_marks_required_fields_without_a_default_as_required() {
        let r = resource("properties", true, false);
        let mut title = field(r.id, "title", "string");
        title.required = true;
        let mut listed_by = field(r.id, "listed_by", "relation");
        listed_by.required = true;
        let mut price = field(r.id, "price", "number");
        price.required = true;

        let fields = vec![title, listed_by, price];
        let perms = [permission(r.id, "agent", "create")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let attrs = create_attributes(&spec);

        let required: Vec<&str> = attrs["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for expected in ["title", "listed_by", "price"] {
            assert!(
                required.contains(&expected),
                "expected `{expected}` in required, got {required:?}"
            );
        }
    }

    #[test]
    fn create_schema_excludes_a_required_field_that_has_a_default_value() {
        let r = resource("properties", true, false);
        let mut title = field(r.id, "title", "string");
        title.required = true;
        let mut status = field(r.id, "status", "string");
        status.required = true;
        status.default_value = Some(json!("active"));

        let fields = vec![title, status];
        let perms = [permission(r.id, "agent", "create")];
        let spec = build_spec(&[r], &fields, &perms, false);
        let attrs = create_attributes(&spec);

        let required: Vec<&str> = attrs["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(
            required.contains(&"title"),
            "title has no default; it should be required, got {required:?}"
        );
        assert!(
            !required.contains(&"status"),
            "status has a default; it should be optional at create time"
        );
    }

    #[test]
    fn list_query_documents_filters_sort_and_pagination() {
        let r = resource("properties", true, false);
        let mut price = field(r.id, "price", "number");
        price.sortable = true;
        let mut title = field(r.id, "title", "string");
        title.sortable = true;
        title.searchable = true;
        let listed_by = field(r.id, "listed_by", "relation");
        let fields = vec![price, title, listed_by];
        let perms = [permission(r.id, "agent", "read")];
        let spec = build_spec(&[r], &fields, &perms, false);

        let params = spec["paths"]["/v1/properties"]["get"]["parameters"]
            .as_array()
            .unwrap();
        let names: Vec<&str> = params.iter().filter_map(|p| p["name"].as_str()).collect();

        for expected in ["_limit", "_offset", "_sort", "fields", "include"] {
            assert!(
                names.contains(&expected),
                "expected `{expected}` in query params, got {names:?}"
            );
        }

        for op in ["price__eq", "price__gte", "price__lte"] {
            assert!(
                names.contains(&op),
                "expected filter param `{op}`, got {names:?}"
            );
        }

        // Text-search ops apply only to searchable fields: `title`, not `price`.
        for op in [
            "title__ilike",
            "title__contains",
            "title__starts_with",
            "title__ends_with",
        ] {
            assert!(names.contains(&op), "expected `{op}` in {names:?}");
        }
        for op in [
            "price__ilike",
            "price__contains",
            "price__starts_with",
            "price__ends_with",
        ] {
            assert!(
                !names.contains(&op),
                "text-search op `{op}` should not be on a non-searchable field"
            );
        }
    }

    #[test]
    fn list_response_documents_pagination_meta() {
        let r = resource("properties", true, false);
        let spec = build_spec(&[r], &[], &[], false);
        let schema = &spec["paths"]["/v1/properties"]["get"]["responses"]["200"]["content"]["application/vnd.api+json"]
            ["schema"];
        let props = schema["properties"]["meta"]["properties"]
            .as_object()
            .expect("meta has a properties object");
        for key in ["limit", "offset", "total", "pages", "currentPage"] {
            let field = props
                .get(key)
                .unwrap_or_else(|| panic!("meta.{key} documented, got {props:?}"));
            assert_eq!(
                field["type"].as_str(),
                Some("integer"),
                "meta.{key} is an integer: {field}"
            );
        }
    }

    #[test]
    fn components_declares_bearer_auth_security_scheme() {
        // Scheme shape is defined once in schemas::components(); metadata
        // path presence and per-op security are covered in metadata.rs.
        let spec = build_spec(&[], &[], &[], false);
        let bearer = &spec["components"]["securitySchemes"]["BearerAuth"];
        assert_eq!(bearer["type"].as_str(), Some("http"));
        assert_eq!(bearer["scheme"].as_str(), Some("bearer"));
    }

    #[test]
    fn info_description_does_not_claim_patch_delete_unimplemented() {
        let spec = build_spec(&[], &[], &[], false);
        let description = spec["info"]["description"].as_str().unwrap();
        assert!(
            !description.to_ascii_lowercase().contains("patch/delete"),
            "info.description still claims PATCH/DELETE are unimplemented; got: {description}"
        );
    }
}
