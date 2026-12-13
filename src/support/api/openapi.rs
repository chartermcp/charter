//! An OpenAPI 3.1 document for the enabled `/v1` resources, built from the live registry.

use std::borrow::Cow;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::query::{self, Column, Op, SystemColumn};
use crate::support::registry::{FieldDef, FieldKind, OnDelete, Relation, ResourceDef};

/// The OpenAPI document for `resources`. Disabled resources are left out.
#[must_use]
pub(crate) fn document(resources: &[&ResourceDef], base: &str) -> Value {
    let base = base.trim_end_matches('/');
    let mut enabled = Vec::with_capacity(resources.len());
    enabled.extend(resources.iter().copied().filter(|resource| resource.enabled));
    enabled.sort_by(|left, right| left.name.cmp(&right.name));

    let mut paths = Map::with_capacity(enabled.len() * 2);
    let mut tags = Vec::with_capacity(enabled.len());
    let mut schemas = shared_schemas();

    for resource in enabled {
        tags.push(tag(resource));
        schemas.extend(resource_schemas(resource));

        let mut collection = Map::new();
        collection.insert("get".into(), list_operation(resource));
        if !resource.read_only {
            collection.insert("post".into(), create_operation(resource));
        }
        paths.insert(format!("/v1/{}", resource.name), Value::Object(collection));

        let mut item = Map::new();
        item.insert("get".into(), show_operation(resource));
        if !resource.read_only {
            item.insert("put".into(), replace_operation(resource));
            item.insert("patch".into(), patch_operation(resource));
            item.insert("delete".into(), delete_operation(resource));
        }
        paths.insert(format!("/v1/{}/{{id}}", resource.name), Value::Object(item));
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Charter",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "servers": [{ "url": base }],
        "tags": tags,
        "paths": paths,
        "components": {
            "securitySchemes": {
                "bearer": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "Access token sent as `Authorization: Bearer`.",
                }
            },
            "schemas": schemas,
        }
    })
}

/// `application/linkset+json` catalog pointing at the two spec URLs.
#[must_use]
pub(crate) fn catalog(base: &str) -> Value {
    let base = base.trim_end_matches('/');

    json!({
        "linkset": [{
            "anchor": format!("{base}/v1"),
            "service-desc": [
                { "href": format!("{base}/openapi.json"), "type": "application/json" },
                { "href": format!("{base}/openapi.yaml"), "type": "application/yaml" },
            ]
        }]
    })
}

fn tag(resource: &ResourceDef) -> Value {
    let mut tag = Map::new();
    tag.insert("name".into(), json!(resource.name));
    if let Some(description) = &resource.description {
        tag.insert("description".into(), json!(description));
    }
    Value::Object(tag)
}

fn shared_schemas() -> Map<String, Value> {
    let mut schemas = Map::with_capacity(3);
    schemas.insert(
        "Meta".into(),
        json!({
            "type": "object",
            "required": ["limit", "offset", "total", "pages", "currentPage"],
            "properties": {
                "limit": { "type": "integer" },
                "offset": { "type": "integer" },
                "total": { "type": "integer" },
                "pages": { "type": "integer" },
                "currentPage": { "type": "integer" },
            }
        }),
    );
    schemas.insert(
        "Error".into(),
        json!({
            "type": "object",
            "required": ["status", "code", "title", "detail"],
            "properties": {
                "status": { "type": "string", "description": "HTTP status code, as a string." },
                "code": { "type": "string" },
                "title": { "type": "string" },
                "detail": { "type": "string" },
                "source": {
                    "type": "object",
                    "description": "A JSON pointer or the query parameter that failed.",
                    "properties": {
                        "pointer": { "type": "string" },
                        "parameter": { "type": "string" },
                    }
                }
            }
        }),
    );
    schemas.insert(
        "Errors".into(),
        json!({
            "type": "object",
            "required": ["errors"],
            "properties": {
                "errors": {
                    "type": "array",
                    "items": { "$ref": "#/components/schemas/Error" }
                }
            }
        }),
    );
    schemas
}

fn resource_schemas(resource: &ResourceDef) -> Map<String, Value> {
    let name = &resource.name;
    let mut schemas = Map::with_capacity(9);
    schemas.insert(format!("{name}_attributes"), attributes(resource, Attrs::Response));
    schemas.insert(format!("{name}_write_attributes"), attributes(resource, Attrs::Write));
    schemas.insert(format!("{name}_patch_attributes"), attributes(resource, Attrs::Patch));
    schemas.insert(
        format!("{name}_resource"),
        json!({
            "type": "object",
            "required": ["type", "id", "attributes"],
            "properties": {
                "type": { "const": name },
                "id": { "type": "string", "format": "uuid" },
                "attributes": { "$ref": format!("#/components/schemas/{name}_attributes") }
            }
        }),
    );
    schemas.insert(
        format!("{name}_document"),
        json!({
            "type": "object",
            "required": ["data"],
            "properties": {
                "data": { "$ref": format!("#/components/schemas/{name}_resource") }
            }
        }),
    );
    schemas.insert(
        format!("{name}_collection"),
        json!({
            "type": "object",
            "required": ["data", "meta"],
            "properties": {
                "data": {
                    "type": "array",
                    "items": { "$ref": format!("#/components/schemas/{name}_resource") }
                },
                "meta": { "$ref": "#/components/schemas/Meta" }
            }
        }),
    );
    schemas.insert(
        format!("{name}_create"),
        write_document(
            name,
            &format!("{name}_write_attributes"),
            needs_attributes(resource),
            false,
        ),
    );
    schemas.insert(
        format!("{name}_replace"),
        write_document(
            name,
            &format!("{name}_write_attributes"),
            needs_attributes(resource),
            true,
        ),
    );
    schemas.insert(
        format!("{name}_patch"),
        write_document(name, &format!("{name}_patch_attributes"), true, true),
    );
    schemas
}

#[derive(Clone, Copy)]
enum Attrs {
    Response,
    Write,
    Patch,
}

fn attributes(resource: &ResourceDef, mode: Attrs) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();

    for field in &resource.fields {
        properties.insert(field.name.clone(), field_schema(field, !field.required));
        if matches!(mode, Attrs::Write) && field.required && field.default_value.is_none() {
            required.push(json!(field.name));
        }
    }

    if matches!(mode, Attrs::Response) {
        for name in ["created_at", "updated_at"] {
            properties.insert(
                name.into(),
                json!({
                    "type": "string",
                    "format": "date-time",
                    "readOnly": true
                }),
            );
            required.push(json!(name));
        }
    }

    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("additionalProperties".into(), json!(false));
    schema.insert("properties".into(), Value::Object(properties));
    if matches!(mode, Attrs::Patch) {
        schema.insert("minProperties".into(), json!(1));
        schema.insert(
            "description".into(),
            json!("At least one attribute. Omitted fields are left unchanged."),
        );
    }
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    Value::Object(schema)
}

/// Create and replace must send every required field that has no default.
fn needs_attributes(resource: &ResourceDef) -> bool {
    resource
        .fields
        .iter()
        .any(|field| field.required && field.default_value.is_none())
}

fn write_document(resource: &str, attributes: &str, require_attributes: bool, with_id: bool) -> Value {
    let mut properties = Map::new();
    properties.insert("type".into(), json!({ "const": resource }));
    if with_id {
        properties.insert(
            "id".into(),
            json!({
                "type": "string",
                "format": "uuid",
                "description": "Must match the id in the URL when sent."
            }),
        );
    }
    properties.insert(
        "attributes".into(),
        json!({ "$ref": format!("#/components/schemas/{attributes}") }),
    );

    let mut required = vec![json!("type")];
    if require_attributes {
        required.push(json!("attributes"));
    }

    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": {
                "type": "object",
                "required": required,
                "properties": properties
            }
        }
    })
}

fn field_schema(field: &FieldDef, nullable: bool) -> Value {
    let mut core = Map::new();

    if field.to_many {
        core.insert("type".into(), json!("array"));
        core.insert("items".into(), json!({ "type": "string", "format": "uuid" }));
    } else {
        match field.kind {
            FieldKind::String | FieldKind::Text => {
                core.insert("type".into(), json!("string"));
            }
            FieldKind::Number | FieldKind::Timestamp => {
                core.insert("type".into(), json!("number"));
            }
            FieldKind::Boolean => {
                core.insert("type".into(), json!("boolean"));
            }
            FieldKind::Datetime => {
                core.insert("type".into(), json!("string"));
                core.insert("format".into(), json!("date-time"));
            }
            FieldKind::Uuid | FieldKind::Relation => {
                core.insert("type".into(), json!("string"));
                core.insert("format".into(), json!("uuid"));
            }
            FieldKind::Enum => {
                core.insert("type".into(), json!("string"));
                if !field.enum_values.is_empty() {
                    core.insert(
                        "enum".into(),
                        Value::Array(field.enum_values.iter().cloned().map(Value::String).collect()),
                    );
                }
            }
            FieldKind::Json | FieldKind::Other => {}
        }
    }

    apply_rules(&mut core, field);

    let mut extras = Map::new();
    if let Some(display) = &field.display_name {
        extras.insert("title".into(), json!(display));
    }
    if let Some(description) = field_description(field) {
        extras.insert("description".into(), json!(description));
    }
    if let Some(relation) = &field.relation {
        extras.insert("x-charter-relation".into(), relation_extension(relation));
    }

    if nullable {
        extras.insert("anyOf".into(), json!([Value::Object(core), { "type": "null" }]));
        return Value::Object(extras);
    }

    core.extend(extras);
    Value::Object(core)
}

fn apply_rules(schema: &mut Map<String, Value>, field: &FieldDef) {
    for (name, args) in &field.validations {
        match name.as_str() {
            "min_length" => insert_number(schema, "minLength", args),
            "max_length" => insert_number(schema, "maxLength", args),
            "regex" => {
                if let Some(pattern) = args.as_str() {
                    schema.insert("pattern".into(), json!(pattern));
                }
            }
            "min_value" => insert_number(schema, "minimum", args),
            "max_value" => insert_number(schema, "maximum", args),
            "between" => {
                if let Some(pair) = args.as_array().filter(|pair| pair.len() == 2) {
                    insert_number(schema, "minimum", &pair[0]);
                    insert_number(schema, "maximum", &pair[1]);
                }
            }
            "multiple_of" => insert_number(schema, "multipleOf", args),
            _ => {}
        }
    }
}

fn insert_number(schema: &mut Map<String, Value>, key: &str, value: &Value) {
    if value.is_number() {
        schema.insert(key.into(), value.clone());
    }
}

fn field_description(field: &FieldDef) -> Option<String> {
    let mut parts = Vec::new();

    if let Some(description) = &field.description {
        parts.push(Cow::Borrowed(description.as_str()));
    }
    if field.unique {
        parts.push(Cow::Borrowed("Values must be unique."));
    }
    for (name, args) in &field.validations {
        if let Some(note) = rule_note(name, args) {
            parts.push(note);
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.iter().map(Cow::as_ref).collect::<Vec<_>>().join(" "))
    }
}

fn rule_note(name: &str, args: &Value) -> Option<Cow<'static, str>> {
    Some(match name {
        "email" => Cow::Borrowed("Must be an email address."),
        "url" => Cow::Borrowed("Must be an http(s) URL."),
        "alpha" => Cow::Borrowed("Letters only."),
        "alpha_num" => Cow::Borrowed("Letters and numbers."),
        "alpha_dash" => Cow::Borrowed("Letters, numbers, dashes, and underscores."),
        "lowercase" => Cow::Borrowed("Must be lowercase."),
        "uppercase" => Cow::Borrowed("Must be uppercase."),
        "decimal" => Cow::Owned(format!("Exactly {args} decimal places.")),
        "datetime" => Cow::Borrowed("Must be an RFC 3339 timestamp."),
        "after_today" => Cow::Borrowed("A date after today."),
        "before_today" => Cow::Borrowed("A date before today."),
        "today_or_after" => Cow::Borrowed("Today or a later date."),
        "today_or_before" => Cow::Borrowed("Today or an earlier date."),
        "uuid" => Cow::Borrowed("Must be a canonical UUID."),
        "json" => Cow::Borrowed("Must be valid JSON text."),
        "one_of" => Cow::Owned(format!("One of {args}.")),
        _ => return None,
    })
}

fn relation_extension(relation: &Relation) -> Value {
    let mut extension = Map::new();
    extension.insert("resource".into(), json!(relation.resource));
    extension.insert("type".into(), json!(relation.kind.as_str()));
    if let Some(name) = &relation.name {
        extension.insert("name".into(), json!(name));
    }
    if let Some(on_delete) = relation.on_delete.filter(|on_delete| *on_delete != OnDelete::Cascade) {
        extension.insert("onDelete".into(), json!(on_delete.as_str()));
    }
    Value::Object(extension)
}

fn list_operation(resource: &ResourceDef) -> Value {
    let description = list_description(resource);

    let mut responses = error_responses(&[
        (
            "400",
            "invalid_query_param, field_not_sortable, or field_not_searchable.",
        ),
        ("401", "unauthenticated."),
        ("403", "forbidden."),
    ]);
    responses.insert(
        "200".into(),
        json_api("A page of records.", &format!("{}_collection", resource.name)),
    );

    json!({
        "operationId": format!("list_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("List {}", resource.name),
        "description": description,
        "security": security(resource),
        "parameters": list_parameters(resource),
        "responses": responses,
    })
}

fn list_description(resource: &ResourceDef) -> String {
    let limit = format!(
        "A list accepts at most {} filters. `include` is not accepted.",
        query::MAX_FILTERS
    );
    let prefix = resource.description.as_ref().map_or(0, String::len);
    let mut description = String::with_capacity(prefix + limit.len() + 32);

    if let Some(text) = &resource.description {
        description.push_str(text);
        description.push_str("\n\n");
    }
    description.push_str(&limit);
    if resource.read_only {
        description.push_str("\n\nThis resource is read-only.");
    }
    description
}

fn show_operation(resource: &ResourceDef) -> Value {
    let mut responses = error_responses(&[
        ("400", "invalid_query_param. A single record accepts `fields` only."),
        ("401", "unauthenticated."),
        ("403", "forbidden."),
        ("404", "not_found."),
    ]);
    responses.insert(
        "200".into(),
        json_api("One record.", &format!("{}_document", resource.name)),
    );

    json!({
        "operationId": format!("show_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("Get one {}", resource.name),
        "security": security(resource),
        "parameters": [id_parameter(), fields_parameter(resource)],
        "responses": responses,
    })
}

fn create_operation(resource: &ResourceDef) -> Value {
    let mut responses = error_responses(&[
        ("400", "bad_request or invalid_json."),
        ("401", "unauthenticated."),
        ("403", "forbidden."),
        ("409", "type_mismatch or conflict."),
        ("422", "unknown_field, required, invalid_type, or invalid_value."),
    ]);
    responses.insert("201".into(), created(resource));

    json!({
        "operationId": format!("create_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("Create a {}", resource.name),
        "security": security(resource),
        "requestBody": body(&format!("{}_create", resource.name)),
        "responses": responses,
    })
}

fn replace_operation(resource: &ResourceDef) -> Value {
    let mut responses = write_responses();
    responses.insert(
        "200".into(),
        json_api("Replaced record.", &format!("{}_document", resource.name)),
    );

    json!({
        "operationId": format!("replace_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("Replace a {}", resource.name),
        "description": "Replaces the record. Omitted fields without a default are cleared.",
        "security": security(resource),
        "parameters": [id_parameter()],
        "requestBody": body(&format!("{}_replace", resource.name)),
        "responses": responses,
    })
}

fn patch_operation(resource: &ResourceDef) -> Value {
    let mut responses = write_responses();
    responses.insert(
        "200".into(),
        json_api("Updated record.", &format!("{}_document", resource.name)),
    );

    json!({
        "operationId": format!("update_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("Update a {}", resource.name),
        "description": "Merges the attributes sent. At least one attribute is required.",
        "security": security(resource),
        "parameters": [id_parameter()],
        "requestBody": body(&format!("{}_patch", resource.name)),
        "responses": responses,
    })
}

fn delete_operation(resource: &ResourceDef) -> Value {
    let mut responses = error_responses(&[
        ("401", "unauthenticated."),
        ("403", "forbidden."),
        ("404", "not_found."),
    ]);
    responses.insert("204".into(), json!({ "description": "Deleted." }));

    json!({
        "operationId": format!("delete_{}", resource.name),
        "tags": [resource.name],
        "summary": format!("Delete a {}", resource.name),
        "security": security(resource),
        "parameters": [id_parameter()],
        "responses": responses,
    })
}

fn write_responses() -> Map<String, Value> {
    error_responses(&[
        ("400", "bad_request or invalid_json."),
        ("401", "unauthenticated."),
        ("403", "forbidden."),
        ("404", "not_found."),
        ("409", "type_mismatch or conflict."),
        ("422", "unknown_field, required, invalid_type, or invalid_value."),
    ])
}

fn created(resource: &ResourceDef) -> Value {
    json!({
        "description": "Created.",
        "headers": {
            "Location": {
                "description": format!("`/v1/{}/{{id}}`", resource.name),
                "schema": { "type": "string" }
            }
        },
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": format!("#/components/schemas/{}_document", resource.name) }
            }
        }
    })
}

fn json_api(description: &str, schema: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": format!("#/components/schemas/{schema}") }
            }
        }
    })
}

fn body(schema: &str) -> Value {
    json!({
        "required": true,
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": format!("#/components/schemas/{schema}") }
            }
        }
    })
}

fn error_responses(entries: &[(&str, &str)]) -> Map<String, Value> {
    entries
        .iter()
        .map(|(status, description)| {
            (
                (*status).to_string(),
                json!({
                    "description": description,
                    "content": {
                        "application/vnd.api+json": {
                            "schema": { "$ref": "#/components/schemas/Errors" }
                        }
                    }
                }),
            )
        })
        .collect()
}

fn security(resource: &ResourceDef) -> Value {
    if resource.allow_anonymous_access {
        json!([{ "bearer": [] }, {}])
    } else {
        json!([{ "bearer": [] }])
    }
}

fn list_parameters(resource: &ResourceDef) -> Vec<Value> {
    let mut parameters = Vec::with_capacity(4 + (resource.fields.len() + 3) * Op::ALL.len());
    parameters.extend([
        json!({
            "name": "_limit",
            "in": "query",
            "description": "Page size.",
            "schema": {
                "type": "integer",
                "minimum": 1,
                "maximum": query::MAX_LIMIT,
                "default": query::DEFAULT_LIMIT,
            }
        }),
        json!({
            "name": "_offset",
            "in": "query",
            "description": "Number of records to skip.",
            "schema": {
                "type": "integer",
                "minimum": 0,
                "maximum": query::MAX_OFFSET,
                "default": 0,
            }
        }),
        json!({
            "name": "_sort",
            "in": "query",
            "description": "Sort by one column. Prefix the name with `-` for descending.",
            "schema": { "type": "string", "enum": sort_values(resource) }
        }),
        fields_parameter(resource),
    ]);

    for field in &resource.fields {
        push_filters(&mut parameters, &Column::Field(Arc::clone(field)));
    }
    for column in [SystemColumn::Id, SystemColumn::CreatedAt, SystemColumn::UpdatedAt] {
        push_filters(&mut parameters, &Column::System(column));
    }

    parameters
}

fn push_filters(parameters: &mut Vec<Value>, column: &Column) {
    for op in Op::ALL {
        if query::operator_allowed(column, op) {
            parameters.push(filter_parameter(column, op));
        }
    }
}

fn sort_values(resource: &ResourceDef) -> Vec<String> {
    let sortable = resource.fields.iter().filter(|field| field.sortable).count();
    let mut values = Vec::with_capacity((3 + sortable) * 2);

    for name in ["id", "created_at", "updated_at"] {
        push_sort(&mut values, name);
    }
    for field in &resource.fields {
        if field.sortable {
            push_sort(&mut values, &field.name);
        }
    }

    values
}

fn push_sort(values: &mut Vec<String>, name: &str) {
    let descending = format!("-{name}");
    values.push(name.to_string());
    values.push(descending);
}

fn fields_parameter(resource: &ResourceDef) -> Value {
    let names = resource
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let description = if names.is_empty() {
        "Comma-separated field names. This resource has no bound fields.".to_string()
    } else {
        format!("Comma-separated subset of {names}. Defaults to every bound field.")
    };

    json!({
        "name": "fields",
        "in": "query",
        "description": description,
        "schema": { "type": "string" }
    })
}

fn id_parameter() -> Value {
    json!({
        "name": "id",
        "in": "path",
        "required": true,
        "description": "Record id.",
        "schema": { "type": "string", "format": "uuid" }
    })
}

fn filter_parameter(column: &Column, op: Op) -> Value {
    let name = if op == Op::Eq {
        column.name().to_string()
    } else {
        format!("{}__{}", column.name(), op.name())
    };

    json!({
        "name": name,
        "in": "query",
        "description": op_description(op),
        "schema": filter_schema(column, op),
    })
}

fn op_description(op: Op) -> Cow<'static, str> {
    match op {
        Op::Eq => Cow::Borrowed("Equal to."),
        Op::Neq => Cow::Borrowed("Not equal to."),
        Op::Gt => Cow::Borrowed("Greater than."),
        Op::Gte => Cow::Borrowed("Greater than or equal to."),
        Op::Lt => Cow::Borrowed("Less than."),
        Op::Lte => Cow::Borrowed("Less than or equal to."),
        Op::In => Cow::Owned(format!(
            "One of 1 to {} comma-separated values.",
            query::MAX_LIST_VALUES
        )),
        Op::Nin => Cow::Owned(format!(
            "None of 1 to {} comma-separated values.",
            query::MAX_LIST_VALUES
        )),
        Op::IsNull => Cow::Borrowed("Present when the value is null. Send `true` or `1`."),
        Op::IsNotNull => Cow::Borrowed("Present when the value is not null. Send `true` or `1`."),
        Op::Like => Cow::Borrowed("Case-sensitive pattern. `%` and `_` are wildcards."),
        Op::Ilike => Cow::Borrowed("Case-insensitive pattern. `%` and `_` are wildcards."),
        Op::Contains => Cow::Borrowed("Contains this text."),
        Op::StartsWith => Cow::Borrowed("Starts with this text."),
        Op::EndsWith => Cow::Borrowed("Ends with this text."),
    }
}

fn filter_schema(column: &Column, op: Op) -> Value {
    if matches!(op, Op::IsNull | Op::IsNotNull) {
        return json!({ "type": "string", "enum": ["true", "1"] });
    }
    if matches!(op, Op::In | Op::Nin) {
        return json!({
            "type": "string",
            "description": format!("1 to {} comma-separated values.", query::MAX_LIST_VALUES),
        });
    }

    match column {
        Column::System(SystemColumn::Id) => json!({ "type": "string", "format": "uuid" }),
        Column::System(SystemColumn::CreatedAt | SystemColumn::UpdatedAt) => {
            json!({ "type": "string", "format": "date-time" })
        }
        Column::Field(field) => match field.kind {
            FieldKind::Boolean => json!({ "type": "string", "enum": ["true", "false", "1", "0"] }),
            FieldKind::Number | FieldKind::Timestamp => json!({ "type": "string", "description": "A number." }),
            FieldKind::Datetime => json!({ "type": "string", "format": "date-time" }),
            FieldKind::Uuid | FieldKind::Relation if !field.to_many => {
                json!({ "type": "string", "format": "uuid" })
            }
            FieldKind::String
            | FieldKind::Text
            | FieldKind::Enum
            | FieldKind::Json
            | FieldKind::Other
            | FieldKind::Uuid
            | FieldKind::Relation => json!({ "type": "string" }),
        },
    }
}
