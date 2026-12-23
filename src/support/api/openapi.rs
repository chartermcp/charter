//! An OpenAPI 3.1 document for the enabled `/v1` resources, built from the live registry.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::query::{self, Column, Op, SystemColumn};
use crate::config::charter::{AuthMode, Charter};
use crate::support::registry::{FieldDef, FieldKind, OnDelete, Relation, ResourceDef};

pub(crate) const EXAMPLE_UUID: &str = "00000000-0000-4000-8000-000000000000";
pub(crate) const EXAMPLE_TIMESTAMP: &str = "2020-01-01T00:00:00Z";

/// The OpenAPI document for `resources`. Disabled resources are left out.
#[must_use]
pub(crate) fn document(resources: &[&ResourceDef], base: &str) -> Value {
    let base = base.trim_end_matches('/');
    let mut enabled = Vec::with_capacity(resources.len());
    enabled.extend(resources.iter().copied().filter(|resource| resource.enabled));
    enabled.sort_by(|left, right| left.name.cmp(&right.name));

    let names = resource_names(&enabled);
    let mut paths = Map::with_capacity(enabled.len() * 2 + 8);
    let mut tags = Vec::with_capacity(enabled.len() + 1);
    let mut schemas = shared_schemas();

    auth_paths(&mut paths);
    tags.push(json!({
        "name": "Auth",
        "description": "Token issue/revoke and self-service account endpoints.",
    }));

    for (resource, names) in enabled.iter().zip(&names) {
        tags.push(tag(resource, names));
        schemas.extend(resource_schemas(resource, names));

        let mut collection = Map::new();
        collection.insert("get".into(), list_operation(resource, names));
        if !resource.read_only {
            collection.insert("post".into(), create_operation(resource, names));
        }
        paths.insert(format!("/v1/{}", resource.name), Value::Object(collection));

        let mut item = Map::new();
        item.insert(
            "parameters".into(),
            json!([{ "$ref": "#/components/parameters/RecordId" }]),
        );
        item.insert("get".into(), get_operation(resource, names));
        if !resource.read_only {
            item.insert("put".into(), replace_operation(resource, names));
            item.insert("patch".into(), patch_operation(resource, names));
            item.insert("delete".into(), delete_operation(resource, names));
        }
        paths.insert(format!("/v1/{}/{{id}}", resource.name), Value::Object(item));
    }

    schemas.extend(auth_schemas());

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Charter",
            "version": env!("CARGO_PKG_VERSION"),
            "description": info_description(),
        },
        "servers": [{
            "url": base,
            "description": "This Charter server"
        }],
        "tags": tags,
        "paths": paths,
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "Access token sent as `Authorization: Bearer`.",
                }
            },
            "parameters": {
                "RecordId": id_parameter(),
            },
            "responses": shared_responses(),
            "schemas": schemas,
        }
    })
}

/// `CHARTER_BASE_URL` when it is set. Otherwise the origin of this request.
#[must_use]
pub(crate) fn origin() -> String {
    laravel::config()
        .section::<Charter>()
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|base| !base.is_empty())
        .map_or_else(|| laravel::url::to("/"), |base| base.trim_end_matches('/').to_string())
}

/// The OpenAPI `info.description`, including the SSO note when password login is off.
#[must_use]
pub(crate) fn info_description() -> String {
    let mut description = String::from(
        "Charter's HTTP API returns JSON:API documents for resource records. Token and self-service account endpoints are under `/api`.",
    );
    if auth_options().mode == AuthMode::Sso {
        description.push_str(
            " Password login is disabled (`CHARTER_AUTH_MODE=sso`); use the web UI social-login flow, then create a token from `/account` or `POST /api/auth/token/session`.",
        );
    }
    description
}

/// Which auth operations the spec and the docs pages include.
pub(crate) struct AuthOptions {
    pub(crate) mode: AuthMode,
    pub(crate) allow_signup: bool,
}

#[must_use]
pub(crate) fn auth_options() -> AuthOptions {
    let config = laravel::config();
    let charter = config.section::<Charter>();
    AuthOptions {
        mode: charter.auth_mode().unwrap_or(AuthMode::Password),
        allow_signup: charter.allows_signup(),
    }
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
                { "href": format!("{base}/openapi.yaml"), "type": "text/yaml" },
            ]
        }]
    })
}

/// OpenAPI names for one resource. `singular_pascal` is the raw resource name when two resources
/// singularize to the same token.
pub(crate) struct Names {
    plural_pascal: String,
    singular_pascal: String,
    pub(crate) label_plural: String,
    pub(crate) label_singular: String,
}

impl Names {
    fn new(plural: &str, singular: &str) -> Self {
        Self {
            plural_pascal: to_pascal(plural),
            singular_pascal: to_pascal(singular),
            label_plural: plural.replace('_', " "),
            label_singular: singular.replace('_', " "),
        }
    }

    fn schema(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.singular_pascal)
    }

    pub(crate) fn singular_phrase(&self) -> String {
        format!("{} {}", article(&self.label_singular), self.label_singular)
    }
}

pub(crate) fn resource_names(resources: &[&ResourceDef]) -> Vec<Names> {
    let singulars = resources
        .iter()
        .map(|resource| to_singular(&resource.name))
        .collect::<Vec<_>>();

    let mut counts = HashMap::<&str, usize>::with_capacity(singulars.len());
    for singular in &singulars {
        *counts.entry(singular).or_default() += 1;
    }

    resources
        .iter()
        .zip(&singulars)
        .map(|(resource, singular)| {
            // `post` and `posts` both singularize to `post` ...
            let singular = if counts[singular.as_str()] > 1 {
                resource.name.as_str()
            } else {
                singular.as_str()
            };
            Names::new(&resource.name, singular)
        })
        .collect()
}

/// `todos` → `todo`, `blog_posts` → `blog_post`, `categories` → `category`, `statuses` → `status`.
fn to_singular(name: &str) -> String {
    if let Some(stem) = name.strip_suffix("ies")
        && !stem.is_empty()
    {
        return format!("{stem}y");
    }

    if let Some(stem) = name.strip_suffix("es")
        && !stem.is_empty()
        && ends_with_sibilant(stem)
    {
        return stem.to_string();
    }

    if !name.ends_with("ss")
        && let Some(stem) = name.strip_suffix('s')
        && !stem.is_empty()
    {
        return stem.to_string();
    }

    name.to_string()
}

fn ends_with_sibilant(stem: &str) -> bool {
    stem.ends_with('s') || stem.ends_with('x') || stem.ends_with('z') || stem.ends_with("ch") || stem.ends_with("sh")
}

fn to_pascal(name: &str) -> String {
    let mut pascal = String::with_capacity(name.len());
    let mut boundary = true;
    for character in name.chars() {
        if character == '_' {
            boundary = true;
            continue;
        }
        if boundary {
            pascal.push(character.to_ascii_uppercase());
            boundary = false;
        } else {
            pascal.push(character);
        }
    }
    pascal
}

fn article(label: &str) -> &'static str {
    match label.as_bytes().first() {
        Some(b'a' | b'e' | b'i' | b'o' | b'u') => "an",
        _ => "a",
    }
}

fn tag(resource: &ResourceDef, names: &Names) -> Value {
    let mut tag = Map::new();
    tag.insert("name".into(), json!(names.plural_pascal));
    if let Some(description) = &resource.description {
        tag.insert("description".into(), json!(description));
    }
    Value::Object(tag)
}

fn shared_schemas() -> Map<String, Value> {
    let mut schemas = Map::with_capacity(3);
    schemas.insert(
        "PaginationMeta".into(),
        json!({
            "type": "object",
            "description": "Page size, offset, and totals for a collection.",
            "required": ["limit", "offset", "total", "pages", "currentPage"],
            "examples": [{
                "limit": query::DEFAULT_LIMIT,
                "offset": 0,
                "total": 1,
                "pages": 1,
                "currentPage": 1
            }],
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
        "JsonApiError".into(),
        json!({
            "type": "object",
            "description": "One JSON:API error.",
            "required": ["status", "code", "title", "detail"],
            "examples": [error_example()],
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
        "ErrorDocument".into(),
        json!({
            "type": "object",
            "description": "A list of JSON:API errors.",
            "required": ["errors"],
            "examples": [{ "errors": [error_example()] }],
            "properties": {
                "errors": {
                    "type": "array",
                    "items": { "$ref": "#/components/schemas/JsonApiError" }
                }
            }
        }),
    );
    schemas
}

fn error_example() -> Value {
    json!({
        "status": "404",
        "code": "not_found",
        "title": "Not Found",
        "detail": "No posts record matched that id"
    })
}

fn error_document(status: &str, code: &str, title: &str, detail: &str, source: Option<Value>) -> Value {
    let mut error = Map::with_capacity(5);
    error.insert("status".into(), json!(status));
    error.insert("code".into(), json!(code));
    error.insert("title".into(), json!(title));
    error.insert("detail".into(), json!(detail));
    if let Some(source) = source {
        error.insert("source".into(), source);
    }
    json!({ "errors": [Value::Object(error)] })
}

fn resource_schemas(resource: &ResourceDef, names: &Names) -> Map<String, Value> {
    let one = names.singular_phrase();
    let label = &names.label_singular;
    let attributes_name = names.schema("Attributes");
    let write_name = names.schema("WriteAttributes");
    let patch_name = names.schema("PatchAttributes");
    let create = format!("Create{}", names.singular_pascal);
    let replace = format!("Replace{}", names.singular_pascal);
    let update = format!("Update{}", names.singular_pascal);

    let mut schemas = Map::with_capacity(12);
    schemas.insert(
        attributes_name.clone(),
        with_description(
            attributes(resource, Attrs::Response),
            format!("Fields returned for {one}."),
        ),
    );
    schemas.insert(
        write_name.clone(),
        with_description(
            attributes(resource, Attrs::Write),
            format!("Fields accepted when creating or replacing {one}."),
        ),
    );
    schemas.insert(patch_name.clone(), attributes(resource, Attrs::Patch));
    schemas.insert(
        names.singular_pascal.clone(),
        with_description(
            json!({
                "type": "object",
                "required": ["type", "id", "attributes"],
                "properties": {
                    "type": { "const": resource.name },
                    "id": {
                        "type": "string",
                        "format": "uuid",
                        "examples": [EXAMPLE_UUID]
                    },
                    "attributes": { "$ref": format!("#/components/schemas/{attributes_name}") }
                }
            }),
            format!("One {label} record."),
        ),
    );
    schemas.insert(
        names.schema("Document"),
        with_description(
            json!({
                "type": "object",
                "required": ["data"],
                "properties": {
                    "data": { "$ref": format!("#/components/schemas/{}", names.singular_pascal) }
                }
            }),
            format!("A document containing one {label} record."),
        ),
    );
    schemas.insert(
        names.schema("Collection"),
        with_description(
            json!({
                "type": "object",
                "required": ["data", "meta"],
                "properties": {
                    "data": {
                        "type": "array",
                        "items": { "$ref": format!("#/components/schemas/{}", names.singular_pascal) }
                    },
                    "meta": { "$ref": "#/components/schemas/PaginationMeta" }
                }
            }),
            format!("A page of {}.", names.label_plural),
        ),
    );
    schemas.insert(
        create.clone(),
        with_description(
            data_object(&resource.name, &write_name, needs_attributes(resource), false),
            format!("Data sent when creating {one}."),
        ),
    );
    schemas.insert(
        format!("{create}Request"),
        with_description(request_document(&create), format!("Request body for creating {one}.")),
    );
    schemas.insert(
        replace.clone(),
        with_description(
            data_object(&resource.name, &write_name, needs_attributes(resource), true),
            format!("Data sent when replacing {one}."),
        ),
    );
    schemas.insert(
        format!("{replace}Request"),
        with_description(request_document(&replace), format!("Request body for replacing {one}.")),
    );
    schemas.insert(
        update.clone(),
        with_description(
            data_object(&resource.name, &patch_name, true, true),
            format!("Data sent when updating {one}."),
        ),
    );
    schemas.insert(
        format!("{update}Request"),
        with_description(request_document(&update), format!("Request body for updating {one}.")),
    );
    schemas
}

fn with_description(mut schema: Value, description: String) -> Value {
    if let Some(object) = schema.as_object_mut() {
        object.insert("description".into(), Value::String(description));
    }
    schema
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
                    "readOnly": true,
                    "examples": [EXAMPLE_TIMESTAMP]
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

fn data_object(resource: &str, attributes: &str, require_attributes: bool, with_id: bool) -> Value {
    let mut properties = Map::new();
    properties.insert("type".into(), json!({ "const": resource }));
    if with_id {
        properties.insert(
            "id".into(),
            json!({
                "type": "string",
                "format": "uuid",
                "description": "Must match the id in the URL when sent.",
                "examples": [EXAMPLE_UUID]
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
        "required": required,
        "properties": properties
    })
}

fn request_document(data: &str) -> Value {
    json!({
        "type": "object",
        "required": ["data"],
        "properties": {
            "data": { "$ref": format!("#/components/schemas/{data}") }
        }
    })
}

fn field_schema(field: &FieldDef, nullable: bool) -> Value {
    let mut core = Map::new();

    if field.to_many {
        core.insert("type".into(), json!("array"));
        core.insert(
            "items".into(),
            json!({
                "type": "string",
                "format": "uuid",
                "examples": [EXAMPLE_UUID]
            }),
        );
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
    add_field_example(&mut core, field);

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

fn add_field_example(schema: &mut Map<String, Value>, field: &FieldDef) {
    if field.to_many {
        return;
    }

    match field.kind {
        FieldKind::Boolean => {
            schema.insert("examples".into(), json!([true]));
        }
        FieldKind::Datetime => insert_example(schema, EXAMPLE_TIMESTAMP),
        FieldKind::Uuid | FieldKind::Relation => insert_example(schema, EXAMPLE_UUID),
        FieldKind::Enum => {
            if let Some(first) = field.enum_values.first() {
                insert_example(schema, first);
            }
        }
        FieldKind::String
        | FieldKind::Text
        | FieldKind::Number
        | FieldKind::Timestamp
        | FieldKind::Json
        | FieldKind::Other => {}
    }
}

/// Skip a stock example when a constraint would reject it.
fn insert_example(schema: &mut Map<String, Value>, example: &str) {
    if schema.contains_key("pattern") {
        return;
    }
    let len = u64::try_from(example.len()).unwrap_or(u64::MAX);
    if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
        && len < min
    {
        return;
    }
    if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
        && len > max
    {
        return;
    }
    schema.insert("examples".into(), json!([example]));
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

pub(crate) fn field_description(field: &FieldDef) -> Option<String> {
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

fn one_of_sentence(args: &Value) -> String {
    let list = match args {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    format!("One of {list}.")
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
        "one_of" => Cow::Owned(one_of_sentence(args)),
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

fn list_operation(resource: &ResourceDef, names: &Names) -> Value {
    let description = list_description(resource);

    let mut responses = auth_responses(&[(
        ErrorCode::BadRequest,
        "invalid_query_param, field_not_sortable, or field_not_searchable.",
    )]);
    responses.insert(
        "200".into(),
        json_api("A page of records.", &names.schema("Collection")),
    );

    json!({
        "operationId": format!("list{}", names.plural_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("List {}", names.label_plural),
        "description": description,
        "security": security(resource),
        "parameters": list_parameters(resource),
        "responses": responses,
    })
}

pub(crate) fn list_description(resource: &ResourceDef) -> String {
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

fn get_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = auth_responses(&[(
        ErrorCode::BadRequest,
        "invalid_query_param. A single record accepts `fields` only.",
    )]);
    responses.insert("404".into(), ref_response("NotFound"));
    responses.insert("200".into(), json_api("One record.", &names.schema("Document")));

    json!({
        "operationId": format!("get{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Get {}", names.singular_phrase()),
        "description": format!(
            "Returns one {}. `fields` is the only accepted query parameter.",
            names.label_singular
        ),
        "security": security(resource),
        "parameters": [fields_parameter(resource)],
        "responses": responses,
    })
}

fn create_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = auth_responses(&[
        (ErrorCode::BadRequest, "bad_request or invalid_json."),
        (ErrorCode::Conflict, "type_mismatch or conflict."),
        (
            ErrorCode::Unprocessable,
            "unknown_field, required, invalid_type, or invalid_value.",
        ),
    ]);
    responses.insert("201".into(), created(&resource.name, names));

    json!({
        "operationId": format!("create{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Create {}", names.singular_phrase()),
        "description": format!("Creates {}.", names.singular_phrase()),
        "security": security(resource),
        "requestBody": body(&format!("Create{}Request", names.singular_pascal)),
        "responses": responses,
    })
}

fn replace_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = write_responses();
    responses.insert("200".into(), json_api("Replaced record.", &names.schema("Document")));

    json!({
        "operationId": format!("replace{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Replace {}", names.singular_phrase()),
        "description": "Replaces the record. Omitted fields without a default are cleared. Omitted fields the caller cannot read or write keep their values.",
        "security": security(resource),
        "requestBody": body(&format!("Replace{}Request", names.singular_pascal)),
        "responses": responses,
    })
}

fn patch_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = write_responses();
    responses.insert("200".into(), json_api("Updated record.", &names.schema("Document")));

    json!({
        "operationId": format!("update{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Update {}", names.singular_phrase()),
        "description": "Merges the attributes sent. At least one attribute is required.",
        "security": security(resource),
        "requestBody": body(&format!("Update{}Request", names.singular_pascal)),
        "responses": responses,
    })
}

fn delete_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = auth_responses(&[]);
    responses.insert("404".into(), ref_response("NotFound"));
    responses.insert("204".into(), json!({ "description": "Deleted." }));

    json!({
        "operationId": format!("delete{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Delete {}", names.singular_phrase()),
        "description": format!("Deletes {}.", names.singular_phrase()),
        "security": security(resource),
        "responses": responses,
    })
}

fn write_responses() -> Map<String, Value> {
    let mut responses = auth_responses(&[
        (ErrorCode::BadRequest, "bad_request or invalid_json."),
        (ErrorCode::Conflict, "type_mismatch or conflict."),
        (
            ErrorCode::Unprocessable,
            "unknown_field, required, invalid_type, or invalid_value.",
        ),
    ]);
    responses.insert("404".into(), ref_response("NotFound"));
    responses
}

fn created(resource: &str, names: &Names) -> Value {
    json!({
        "description": "Created.",
        "headers": {
            "Location": {
                "description": format!("`/v1/{resource}/{{id}}`"),
                "schema": { "type": "string" }
            }
        },
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": format!("#/components/schemas/{}", names.schema("Document")) }
            }
        }
    })
}

#[derive(Clone, Copy)]
enum ErrorCode {
    BadRequest,
    Unauthenticated,
    Forbidden,
    NotFound,
    Conflict,
    Unprocessable,
}

impl ErrorCode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "400",
            Self::Unauthenticated => "401",
            Self::Forbidden => "403",
            Self::NotFound => "404",
            Self::Conflict => "409",
            Self::Unprocessable => "422",
        }
    }

    fn example(self) -> Value {
        match self {
            Self::BadRequest => error_document(
                "400",
                "invalid_query_param",
                "Bad Request",
                "`_limit` must be a whole number from 1 to 1000",
                Some(json!({ "parameter": "_limit" })),
            ),
            Self::Unauthenticated => error_document(
                "401",
                "unauthenticated",
                "Unauthorized",
                "send a credential as `Authorization: Bearer <token>`",
                None,
            ),
            Self::Forbidden => error_document(
                "403",
                "forbidden",
                "Forbidden",
                "creating posts records is not allowed for your role",
                None,
            ),
            Self::NotFound => error_document("404", "not_found", "Not Found", "No posts record matched that id", None),
            Self::Conflict => error_document(
                "409",
                "conflict",
                "Conflict",
                "a posts record already holds that value for unique field(s) `slug`",
                None,
            ),
            Self::Unprocessable => error_document(
                "422",
                "required",
                "Unprocessable Entity",
                "`title` is required",
                Some(json!({ "pointer": "/data/attributes/title" })),
            ),
        }
    }
}

fn shared_responses() -> Map<String, Value> {
    let mut responses = Map::with_capacity(6);
    responses.insert(
        "BadRequest".into(),
        error_body(
            "The body is not JSON, it is not a JSON:API document, or a query parameter is invalid.",
            ErrorCode::BadRequest,
        ),
    );
    responses.insert(
        "Unauthenticated".into(),
        error_body(
            "The bearer token is missing, invalid, expired, or revoked.",
            ErrorCode::Unauthenticated,
        ),
    );
    responses.insert(
        "Forbidden".into(),
        error_body(
            "The caller's roles do not allow this action, or the resource is read-only.",
            ErrorCode::Forbidden,
        ),
    );
    responses.insert(
        "NotFound".into(),
        error_body(
            "The resource does not exist, or no record has that id.",
            ErrorCode::NotFound,
        ),
    );
    responses.insert(
        "Conflict".into(),
        error_body(
            "A unique value is already taken, or `data.type` / `data.id` does not match.",
            ErrorCode::Conflict,
        ),
    );
    responses.insert(
        "UnprocessableEntity".into(),
        error_body("A field value failed validation.", ErrorCode::Unprocessable),
    );
    responses
}

fn auth_responses(entries: &[(ErrorCode, &str)]) -> Map<String, Value> {
    let mut responses = error_responses(entries);
    responses.insert("401".into(), ref_response("Unauthenticated"));
    responses.insert("403".into(), ref_response("Forbidden"));
    responses
}

fn ref_response(name: &str) -> Value {
    json!({ "$ref": format!("#/components/responses/{name}") })
}

fn error_body(description: &str, status: ErrorCode) -> Value {
    json!({
        "description": description,
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": "#/components/schemas/ErrorDocument" },
                "example": status.example(),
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

fn error_responses(entries: &[(ErrorCode, &str)]) -> Map<String, Value> {
    entries
        .iter()
        .map(|(status, description)| (status.as_str().to_string(), error_body(description, *status)))
        .collect()
}

fn security(resource: &ResourceDef) -> Value {
    if resource.allow_anonymous_access {
        json!([{ "bearerAuth": [] }, {}])
    } else {
        json!([{ "bearerAuth": [] }])
    }
}

pub(crate) fn list_parameters(resource: &ResourceDef) -> Vec<Value> {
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

pub(crate) fn fields_parameter(resource: &ResourceDef) -> Value {
    let names = resource
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let description = if names.is_empty() {
        "Comma-separated field names. This resource has no bound fields. `id`, `created_at` and `updated_at` may be named and are always returned.".to_string()
    } else {
        format!(
            "Comma-separated subset of {names}. Defaults to every bound field. `id`, `created_at` and `updated_at` may be named and are always returned."
        )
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
        "schema": {
            "type": "string",
            "format": "uuid",
            "examples": [EXAMPLE_UUID]
        }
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
        return json!({ "type": "string", "enum": ["true", "1"], "examples": ["true"] });
    }
    if matches!(op, Op::In | Op::Nin) {
        return json!({
            "type": "string",
            "description": format!("1 to {} comma-separated values.", query::MAX_LIST_VALUES),
        });
    }

    match column {
        Column::System(SystemColumn::Id) => {
            json!({ "type": "string", "format": "uuid", "examples": [EXAMPLE_UUID] })
        }
        Column::System(SystemColumn::CreatedAt | SystemColumn::UpdatedAt) => {
            json!({ "type": "string", "format": "date-time", "examples": [EXAMPLE_TIMESTAMP] })
        }
        Column::Field(field) => match field.kind {
            FieldKind::Boolean => {
                json!({ "type": "string", "enum": ["true", "false", "1", "0"], "examples": ["true"] })
            }
            FieldKind::Number | FieldKind::Timestamp => json!({ "type": "string", "description": "A number." }),
            FieldKind::Datetime => {
                json!({ "type": "string", "format": "date-time", "examples": [EXAMPLE_TIMESTAMP] })
            }
            FieldKind::Uuid | FieldKind::Relation if !field.to_many => {
                json!({ "type": "string", "format": "uuid", "examples": [EXAMPLE_UUID] })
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

fn auth_paths(paths: &mut Map<String, Value>) {
    let AuthOptions { mode, allow_signup } = auth_options();

    if mode == AuthMode::Password {
        paths.insert(
            "/api/auth/token".into(),
            json!({
                "post": {
                    "tags": ["Auth"],
                    "operationId": "issueToken",
                    "summary": "Issue an access token with email and password",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/IssueTokenRequest" }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "Token issued.",
                            "content": {
                                "application/json": {
                                    "schema": { "$ref": "#/components/schemas/TokenResponse" }
                                }
                            }
                        },
                        "400": { "$ref": "#/components/responses/BadRequest" },
                        "401": { "$ref": "#/components/responses/Unauthenticated" },
                        "422": { "$ref": "#/components/responses/UnprocessableEntity" },
                    }
                },
                "delete": {
                    "tags": ["Auth"],
                    "operationId": "revokeToken",
                    "summary": "Revoke the access token sent as Bearer credential",
                    "security": [{ "bearerAuth": [] }],
                    "responses": {
                        "204": { "description": "Token revoked." },
                        "401": { "$ref": "#/components/responses/Unauthenticated" },
                    }
                }
            }),
        );
    } else {
        paths.insert(
            "/api/auth/token".into(),
            json!({
                "delete": {
                    "tags": ["Auth"],
                    "operationId": "revokeToken",
                    "summary": "Revoke the access token sent as Bearer credential",
                    "security": [{ "bearerAuth": [] }],
                    "responses": {
                        "204": { "description": "Token revoked." },
                        "401": { "$ref": "#/components/responses/Unauthenticated" },
                    }
                }
            }),
        );
        paths.insert(
            "/api/auth/token/session".into(),
            json!({
                "post": {
                    "tags": ["Auth"],
                    "operationId": "issueTokenFromSession",
                    "summary": "Issue an access token for the current web session (after SSO)",
                    "description": "Requires a web session cookie from the SSO/login UI. CSRF applies.",
                    "requestBody": {
                        "required": false,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "name": { "type": "string", "default": "api" }
                                    }
                                }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "Token issued.",
                            "content": {
                                "application/json": {
                                    "schema": { "$ref": "#/components/schemas/TokenResponse" }
                                }
                            }
                        },
                        "401": { "$ref": "#/components/responses/Unauthenticated" },
                    }
                }
            }),
        );
    }

    if allow_signup && mode == AuthMode::Password {
        paths.insert(
            "/api/users".into(),
            json!({
                "post": {
                    "tags": ["Auth"],
                    "operationId": "signUp",
                    "summary": "Create a user account",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/SignUpRequest" }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "User created.",
                            "content": {
                                "application/json": {
                                    "schema": { "$ref": "#/components/schemas/UserResponse" }
                                }
                            }
                        },
                        "400": { "$ref": "#/components/responses/BadRequest" },
                        "403": { "$ref": "#/components/responses/Forbidden" },
                        "409": { "$ref": "#/components/responses/Conflict" },
                        "422": { "$ref": "#/components/responses/UnprocessableEntity" },
                    }
                }
            }),
        );
    }

    let mut user_item = Map::new();
    user_item.insert(
        "get".into(),
        json!({
            "tags": ["Auth"],
            "operationId": "getCurrentUser",
            "summary": "Get the authenticated user",
            "security": [{ "bearerAuth": [] }],
            "responses": {
                "200": {
                    "description": "Current user.",
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/UserResponse" }
                        }
                    }
                },
                "401": { "$ref": "#/components/responses/Unauthenticated" },
            }
        }),
    );
    user_item.insert(
        "patch".into(),
        json!({
            "tags": ["Auth"],
            "operationId": "updateCurrentUser",
            "summary": "Update the authenticated user's name and/or email",
            "security": [{ "bearerAuth": [] }],
            "requestBody": {
                "required": true,
                "content": {
                    "application/json": {
                        "schema": { "$ref": "#/components/schemas/UpdateProfileRequest" }
                    }
                }
            },
            "responses": {
                "200": {
                    "description": "Updated user.",
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/UserResponse" }
                        }
                    }
                },
                "400": { "$ref": "#/components/responses/BadRequest" },
                "401": { "$ref": "#/components/responses/Unauthenticated" },
                "409": { "$ref": "#/components/responses/Conflict" },
                "422": { "$ref": "#/components/responses/UnprocessableEntity" },
            }
        }),
    );
    paths.insert("/api/user".into(), Value::Object(user_item));

    if mode == AuthMode::Password {
        paths.insert(
            "/api/user/password".into(),
            json!({
                "put": {
                    "tags": ["Auth"],
                    "operationId": "changePassword",
                    "summary": "Change the authenticated user's password",
                    "security": [{ "bearerAuth": [] }],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/ChangePasswordRequest" }
                            }
                        }
                    },
                    "responses": {
                        "204": { "description": "Password updated." },
                        "400": { "$ref": "#/components/responses/BadRequest" },
                        "401": { "$ref": "#/components/responses/Unauthenticated" },
                        "422": { "$ref": "#/components/responses/UnprocessableEntity" },
                    }
                }
            }),
        );
    }
}

fn auth_schemas() -> Map<String, Value> {
    let mut schemas = Map::new();
    schemas.insert(
        "IssueTokenRequest".into(),
        json!({
            "type": "object",
            "required": ["email", "password"],
            "properties": {
                "email": { "type": "string", "format": "email" },
                "password": { "type": "string", "format": "password" },
                "name": { "type": "string", "description": "Token label", "default": "api" },
            }
        }),
    );
    schemas.insert(
        "TokenResponse".into(),
        json!({
            "type": "object",
            "required": ["access_token", "token_type", "expires_at"],
            "properties": {
                "access_token": { "type": "string" },
                "token_type": { "type": "string", "enum": ["Bearer"] },
                "expires_at": { "type": "string", "format": "date-time" },
            }
        }),
    );
    schemas.insert(
        "SignUpRequest".into(),
        json!({
            "type": "object",
            "required": ["name", "email", "password"],
            "properties": {
                "name": { "type": "string" },
                "email": { "type": "string", "format": "email" },
                "password": { "type": "string", "format": "password", "minLength": 8, "maxLength": 128 },
            }
        }),
    );
    schemas.insert(
        "UpdateProfileRequest".into(),
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "email": { "type": "string", "format": "email" },
            }
        }),
    );
    schemas.insert(
        "ChangePasswordRequest".into(),
        json!({
            "type": "object",
            "required": ["current_password", "password"],
            "properties": {
                "current_password": { "type": "string", "format": "password" },
                "password": { "type": "string", "format": "password", "minLength": 8, "maxLength": 128 },
            }
        }),
    );
    schemas.insert(
        "UserResponse".into(),
        json!({
            "type": "object",
            "required": ["id", "name", "email", "roles"],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "email": { "type": "string", "format": "email" },
                "email_verified_at": { "type": ["string", "null"], "format": "date-time" },
                "provider": { "type": ["string", "null"] },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" },
                "roles": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["id", "name"],
                        "properties": {
                            "id": { "type": "string", "format": "uuid" },
                            "name": { "type": "string" },
                        }
                    }
                }
            }
        }),
    );
    schemas
}
