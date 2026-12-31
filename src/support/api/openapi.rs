//! An OpenAPI 3.1 document for the enabled `/v1` resources, built from the live registry.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::query::{self, Column, Op, SystemColumn};
use laravel::time::{Dates, ToSpan};

use crate::config::charter::{AuthMode, Charter};
use crate::support::registry::{FieldDef, FieldKind, ResourceDef};
use crate::support::relation::{OnDelete, Relation};
use crate::support::sensitive::MASK;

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
    let mut paths = Map::with_capacity(enabled.len() * 2 + 9);
    let mut tags = Vec::with_capacity(enabled.len() + 2);
    let mut schemas = shared_schemas();
    let example_resource = enabled.first().copied();

    paths.insert("/v1".into(), json!({ "get": resource_index_operation() }));
    tags.push(json!({
        "name": "Resources",
        "description": "The `/v1` collection root and enabled resource records.",
    }));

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
                "Reveal": reveal_parameter("reveal"),
                "RevealSensitive": reveal_parameter("reveal_sensitive"),
                "RevealSecrets": reveal_header(),
            },
            "responses": shared_responses(example_resource),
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
        "Charter's HTTP API returns JSON:API documents for resource records. `GET /v1` lists the enabled resources the caller can read. Token and self-service account endpoints are under `/api`.",
    );
    if auth_options().mode == AuthMode::Sso {
        description.push_str(
            "\n\nPassword login is off (`CHARTER_AUTH_MODE=sso`). Sign in through the web UI, then create a token from `/account` or `POST /api/auth/token/session`.",
        );
    }
    write!(
        description,
        "\n\nCharter masks a stored sensitive field as `{MASK}` and returns `null` when the field is empty. To read the plaintext, send `?reveal=true`, `?reveal_sensitive=true`, or `X-Reveal-Secrets: true`. The caller must be allowed to read the field, and `CHARTER_REVEAL_SECRETS` must be true. If that variable is false or unset, Charter ignores the reveal request."
    )
    .expect("BUG: fmt::Write for String is infallible");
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
    let charter = laravel::config().section::<crate::config::charter::Charter>().clone();
    let mut entry = json!({
        "anchor": format!("{base}/v1"),
        "service-desc": [
            { "href": format!("{base}/openapi.json"), "type": "application/json" },
            { "href": format!("{base}/openapi.yaml"), "type": "text/yaml" },
        ]
    });

    if !charter.disable_docs {
        entry["service-doc"] = json!([{
            "href": format!("{base}/docs"),
            "type": "text/html",
        }]);
    }
    if !charter.disable_llms {
        entry["service-meta"] = json!([{
            "href": format!("{base}/llms.txt"),
            "type": "text/markdown",
        }]);
    }

    json!({ "linkset": [entry] })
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

pub(crate) fn indefinite_article(name: &str) -> &'static str {
    match name.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u' | 'A' | 'E' | 'I' | 'O' | 'U') => "an",
        _ => "a",
    }
}

fn article(label: &str) -> &'static str {
    indefinite_article(label)
}

pub(crate) fn conflict_detail(resource: &str, field: &str) -> String {
    format!(
        "{} {resource} record already holds that value for unique field(s) `{field}`",
        indefinite_article(resource)
    )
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
    let mut schemas = Map::with_capacity(5);
    schemas.insert(
        "ResourceIndexItem".into(),
        json!({
            "type": "object",
            "description": "One enabled resource the caller can read.",
            "required": ["type", "id", "attributes", "links"],
            "properties": {
                "type": { "const": "resources" },
                "id": { "type": "string", "description": "Resource name." },
                "attributes": {
                    "type": "object",
                    "required": ["name"],
                    "properties": {
                        "name": { "type": "string" }
                    }
                },
                "links": {
                    "type": "object",
                    "required": ["related"],
                    "properties": {
                        "related": { "type": "string", "description": "`/v1/{resource}`" }
                    }
                }
            }
        }),
    );
    schemas.insert(
        "ResourceIndex".into(),
        json!({
            "type": "object",
            "description": "Enabled resources the caller can read.",
            "required": ["data", "links"],
            "properties": {
                "data": {
                    "type": "array",
                    "items": { "$ref": "#/components/schemas/ResourceIndexItem" }
                },
                "links": {
                    "type": "object",
                    "required": ["self"],
                    "properties": {
                        "self": { "type": "string", "examples": ["/v1"] }
                    }
                }
            }
        }),
    );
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
    if !resource.read_only {
        schemas.insert(
            write_name.clone(),
            with_description(
                attributes(resource, Attrs::Write),
                format!("Fields accepted when creating or replacing {one}."),
            ),
        );
        schemas.insert(patch_name.clone(), attributes(resource, Attrs::Patch));
    }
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
    if !resource.read_only {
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
    }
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
        properties.insert(field.name.clone(), field_schema(field, mode));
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

fn field_schema(field: &FieldDef, mode: Attrs) -> Value {
    let response = matches!(mode, Attrs::Response);
    let nullable = !field.required;
    let mut core = typed_schema(field);

    apply_rules(&mut core, field);
    if !(response && field.sensitive) {
        add_field_example(&mut core, field);
    }

    let mut extras = Map::new();
    if let Some(display) = &field.display_name {
        extras.insert("title".into(), json!(display));
    }
    if let Some(description) = field_schema_description(field, mode) {
        extras.insert("description".into(), json!(description));
    }
    if field.sensitive {
        extras.insert("x-charter-sensitive".into(), json!(true));
    }
    if let Some(relation) = &field.relation {
        extras.insert("x-charter-relation".into(), relation_extension(relation));
    }

    if response && field.sensitive {
        extras.insert("examples".into(), json!([MASK]));
        extras.insert("anyOf".into(), sensitive_read_any_of(core));
        return Value::Object(extras);
    }

    if nullable {
        extras.insert("anyOf".into(), json!([Value::Object(core), { "type": "null" }]));
        return Value::Object(extras);
    }

    core.extend(extras);
    Value::Object(core)
}

fn typed_schema(field: &FieldDef) -> Map<String, Value> {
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
        return core;
    }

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
            let values = writable_enum_values(field);
            if !values.is_empty() {
                core.insert(
                    "enum".into(),
                    Value::Array(values.into_iter().map(Value::String).collect()),
                );
            }
        }
        FieldKind::Json | FieldKind::Other => {}
    }

    core
}

/// Default reads return the mask string or null. Revealed reads keep the original field type.
fn sensitive_read_any_of(revealed: Map<String, Value>) -> Value {
    json!([
        {
            "type": "string",
            "const": MASK,
            "description": "Returned instead of the stored value unless the read is revealed.",
        },
        Value::Object(revealed),
        { "type": "null" }
    ])
}

fn field_schema_description(field: &FieldDef, mode: Attrs) -> Option<String> {
    let mut description = field_description(field).unwrap_or_default();
    if field.sensitive && !matches!(mode, Attrs::Response) {
        if !description.is_empty() {
            description.push(' ');
        }
        write!(description, "Send the plaintext value. Charter refuses `{MASK}`.")
            .expect("BUG: fmt::Write for String is infallible");
    }
    (!description.is_empty()).then_some(description)
}

fn add_field_example(schema: &mut Map<String, Value>, field: &FieldDef) {
    if field.to_many {
        return;
    }

    schema.insert("examples".into(), json!([attribute_example(field)]));
}

/// Values writes accept: `enum_values` ∩ binding `one_of` when `one_of` is present.
#[must_use]
pub(crate) fn writable_enum_values(field: &FieldDef) -> Vec<String> {
    let Some(allowed) = field.validations.get("one_of").and_then(Value::as_array) else {
        return field.enum_values.clone();
    };

    field
        .enum_values
        .iter()
        .filter(|value| allowed.iter().any(|item| item.as_str() == Some(value.as_str())))
        .cloned()
        .collect()
}

/// A value that should pass this field's write validations.
#[must_use]
pub(crate) fn attribute_example(field: &FieldDef) -> Value {
    if field.to_many {
        return json!([EXAMPLE_UUID]);
    }

    match field.kind {
        FieldKind::Boolean => json!(true),
        FieldKind::Datetime => json!(datetime_example(field)),
        FieldKind::Uuid | FieldKind::Relation => json!(EXAMPLE_UUID),
        FieldKind::Enum => writable_enum_values(field)
            .first()
            .map_or_else(|| json!(text_example(field)), |value| json!(value)),
        FieldKind::Number | FieldKind::Timestamp => number_example(field),
        FieldKind::Json => json!({}),
        FieldKind::String | FieldKind::Text | FieldKind::Other => json!(text_example(field)),
    }
}

fn datetime_example(field: &FieldDef) -> String {
    let now = laravel::now();
    let at = if field.validations.contains_key("after_today") {
        now.plus(1.days())
    } else if field.validations.contains_key("before_today") {
        now.minus(1.days())
    } else if field.validations.contains_key("today_or_after") || field.validations.contains_key("today_or_before") {
        now
    } else {
        return EXAMPLE_TIMESTAMP.to_string();
    };

    at.format("%Y-%m-%dT%H:%M:%SZ")
}

fn text_example(field: &FieldDef) -> String {
    if field.validations.contains_key("email") {
        return if field.unique {
            "docs-example@example.com".to_string()
        } else {
            "ada@example.com".to_string()
        };
    }
    if field.validations.contains_key("url") {
        return "https://example.com".to_string();
    }
    if let Some(pattern) = field.validations.get("regex").and_then(Value::as_str) {
        return regex_example(pattern);
    }

    let min_length = length_bound(field, "min_length").unwrap_or(0);
    let max_length = length_bound(field, "max_length");
    let mut sample = if field.unique {
        format!("example-{}", field.name.replace('_', "-"))
    } else {
        readable_sample(&field.name)
    };
    if field.validations.contains_key("uppercase") {
        sample.make_ascii_uppercase();
    } else if field.validations.contains_key("lowercase") || field.validations.contains_key("alpha_dash") {
        sample.make_ascii_lowercase();
    }
    if field.validations.contains_key("alpha") {
        sample.retain(|character| character.is_ascii_alphabetic());
    } else if field.validations.contains_key("alpha_num") {
        sample.retain(|character| character.is_ascii_alphanumeric());
    } else if field.validations.contains_key("alpha_dash") {
        sample.retain(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_');
    }
    if sample.is_empty() {
        sample.push_str(if field.validations.contains_key("uppercase") {
            "VALUE"
        } else {
            "value"
        });
    }

    let pad = if field.validations.contains_key("uppercase") {
        'A'
    } else {
        'a'
    };
    while sample.chars().count() < min_length {
        sample.push(pad);
    }

    if let Some(max_length) = max_length.filter(|max| *max >= min_length) {
        let count = sample.chars().count();
        if count > max_length {
            sample = sample.chars().take(max_length).collect();
        }
    }

    sample
}

fn readable_sample(name: &str) -> String {
    let mut chars = name.replace('_', " ").chars().collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        first.make_ascii_uppercase();
    }
    chars.into_iter().collect()
}

fn length_bound(field: &FieldDef, rule: &str) -> Option<usize> {
    let length = field.validations.get(rule)?.as_u64()?;
    // INTENTIONAL: a length that does not fit in usize is omitted from the generated example bound.
    usize::try_from(length).ok()
}

fn number_example(field: &FieldDef) -> Value {
    let minimum = numeric(field, "min_value").or_else(|| between(field, 0));
    let maximum = numeric(field, "max_value").or_else(|| between(field, 1));

    if let Some(step) = numeric(field, "multiple_of").filter(|step| *step > 0.0) {
        return json_number(stepped_example(step, minimum, maximum));
    }

    let value = match (minimum, maximum) {
        (Some(minimum), Some(maximum)) if minimum <= maximum => minimum,
        (Some(minimum), _) => minimum,
        (None, Some(maximum)) => maximum.min(1.0),
        (None, None) => 1.0,
    };
    json_number(value)
}

fn stepped_example(step: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let mut value = step;
    if let Some(minimum) = minimum {
        value = (minimum / step).ceil() * step;
    }
    if let Some(maximum) = maximum
        && value > maximum
    {
        value = (maximum / step).floor() * step;
    }
    value
}

fn numeric(field: &FieldDef, rule: &str) -> Option<f64> {
    field.validations.get(rule)?.as_f64()
}

fn between(field: &FieldDef, index: usize) -> Option<f64> {
    field.validations.get("between")?.as_array()?.get(index)?.as_f64()
}

fn json_number(value: f64) -> Value {
    if value.is_finite() {
        let rounded = value.round();
        if (value - rounded).abs() < 1e-9 && (i64::MIN as f64..i64::MAX as f64).contains(&rounded) {
            return json!(rounded as i64);
        }
    }

    serde_json::Number::from_f64(value).map_or(json!(1), Value::Number)
}

fn regex_example(pattern: &str) -> String {
    match pattern {
        "^[A-Z]{3}-[0-9]{4}$" => "DOC-0001".to_string(),
        r"^\+?[0-9 ()-]{7,20}$" => "555-0100".to_string(),
        _ => generate_regex_sample(pattern).unwrap_or_else(|| "example".to_string()),
    }
}

/// Build a sample from a small subset of regex syntax used by field bindings.
fn generate_regex_sample(pattern: &str) -> Option<String> {
    let chars = pattern.chars().collect::<Vec<_>>();
    let mut index = 0;
    if chars.first() == Some(&'^') {
        index = 1;
    }
    let mut sample = String::new();
    while index < chars.len() {
        if chars[index] == '$' && index + 1 == chars.len() {
            break;
        }
        let (piece, next) = regex_piece(&chars, index)?;
        sample.push_str(&piece);
        index = next;
    }
    Some(sample)
}

fn regex_piece(chars: &[char], index: usize) -> Option<(String, usize)> {
    let (atom, mut next) = regex_atom(chars, index)?;
    let (min, max, after) = regex_quantifier(chars, next);
    next = after;
    let count = min.max(1).min(max.unwrap_or(min.max(1)));
    let count = if min == 0 { 0 } else { count };
    Some((atom.repeat(count), next))
}

fn regex_quantifier(chars: &[char], index: usize) -> (usize, Option<usize>, usize) {
    match chars.get(index) {
        Some('?') => (0, Some(1), index + 1),
        Some('*') => (0, None, index + 1),
        Some('+') => (1, None, index + 1),
        Some('{') => parse_braces(chars, index).unwrap_or((1, Some(1), index)),
        _ => (1, Some(1), index),
    }
}

fn parse_braces(chars: &[char], index: usize) -> Option<(usize, Option<usize>, usize)> {
    let mut cursor = index + 1;
    let start = cursor;
    while chars.get(cursor).is_some_and(char::is_ascii_digit) {
        cursor += 1;
    }
    let min = chars.get(start..cursor)?.iter().collect::<String>().parse().ok()?;
    let max = if chars.get(cursor) == Some(&',') {
        cursor += 1;
        let max_start = cursor;
        while chars.get(cursor).is_some_and(char::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == max_start {
            None
        } else {
            Some(chars.get(max_start..cursor)?.iter().collect::<String>().parse().ok()?)
        }
    } else {
        Some(min)
    };
    if chars.get(cursor) != Some(&'}') {
        return None;
    }
    Some((min, max, cursor + 1))
}

fn regex_atom(chars: &[char], index: usize) -> Option<(String, usize)> {
    match chars.get(index)? {
        '\\' => {
            let escaped = *chars.get(index + 1)?;
            Some((escaped.to_string(), index + 2))
        }
        '[' => regex_class(chars, index),
        '(' => {
            let mut depth = 1;
            let mut cursor = index + 1;
            while cursor < chars.len() && depth > 0 {
                match chars[cursor] {
                    '\\' => cursor += 2,
                    '(' => {
                        depth += 1;
                        cursor += 1;
                    }
                    ')' => {
                        depth -= 1;
                        cursor += 1;
                    }
                    _ => cursor += 1,
                }
            }
            let inner = chars.get(index + 1..cursor.saturating_sub(1))?;
            let generated = generate_regex_sample(&inner.iter().collect::<String>())?;
            Some((generated, cursor))
        }
        '.' => Some(("x".to_string(), index + 1)),
        '|' => Some((String::new(), index + 1)),
        other => Some((other.to_string(), index + 1)),
    }
}

fn regex_class(chars: &[char], index: usize) -> Option<(String, usize)> {
    let mut cursor = index + 1;
    let negated = chars.get(cursor) == Some(&'^');
    if negated {
        cursor += 1;
    }
    let mut allowed = Vec::new();
    while cursor < chars.len() && chars[cursor] != ']' {
        if chars[cursor] == '\\' {
            allowed.push(*chars.get(cursor + 1)?);
            cursor += 2;
            continue;
        }
        if chars.get(cursor + 1) == Some(&'-') && chars.get(cursor + 2).is_some_and(|end| *end != ']') {
            let start = chars[cursor];
            let end = chars[cursor + 2];
            for code in start as u32..=end as u32 {
                if let Some(character) = char::from_u32(code) {
                    allowed.push(character);
                }
            }
            cursor += 3;
            continue;
        }
        allowed.push(chars[cursor]);
        cursor += 1;
    }
    if chars.get(cursor) != Some(&']') {
        return None;
    }
    let pick = if negated { 'x' } else { preferred_class_char(&allowed)? };
    Some((pick.to_string(), cursor + 1))
}

fn preferred_class_char(allowed: &[char]) -> Option<char> {
    const PREFERRED: &[char] = &['A', 'B', 'C', '1', '2', '3', 'a', '0', '-', ' '];
    PREFERRED
        .iter()
        .copied()
        .find(|candidate| allowed.contains(candidate))
        .or_else(|| allowed.first().copied())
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
    if field.sensitive {
        parts.push(Cow::Owned(sensitive_read_note()));
    }
    for (name, args) in &field.validations {
        if name == "one_of" && field.kind == FieldKind::Enum {
            let values = writable_enum_values(field);
            if !values.is_empty() {
                parts.push(Cow::Owned(format!("One of {}.", values.join(", "))));
            }
            continue;
        }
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

fn sensitive_read_note() -> String {
    format!(
        "This field is sensitive. A default read returns `{MASK}` when a value is stored, or `null` when it is empty. A revealed read returns the stored value. Reveal needs read permission on the field, `?reveal=true` or `X-Reveal-Secrets: true`, and `CHARTER_REVEAL_SECRETS=true`."
    )
}

fn has_sensitive(resource: &ResourceDef) -> bool {
    resource.fields.iter().any(|field| field.sensitive)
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

fn resource_index_operation() -> Value {
    json!({
        "operationId": "listResources",
        "tags": ["Resources"],
        "summary": "List readable resources",
        "description": "Returns a JSON:API index of enabled resources the caller can read. Content-Type is `application/vnd.api+json`. An unauthenticated caller with no anonymous resources receives 401.",
        "security": [{ "bearerAuth": [] }, {}],
        "responses": {
            "200": {
                "description": "Enabled resources the caller can read.",
                "content": {
                    "application/vnd.api+json": {
                        "schema": { "$ref": "#/components/schemas/ResourceIndex" }
                    }
                }
            },
            "401": { "$ref": "#/components/responses/Unauthenticated" }
        }
    })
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

#[must_use]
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
    if has_sensitive(resource) {
        description.push_str("\n\n");
        description.push_str(&sensitive_read_note());
        description.push_str(
            " You cannot sort by a sensitive field. Charter refuses filters that compare its value. `is_null` and `is_not_null` still work.",
        );
    }
    description
}

/// Query and header parameters accepted when reading one record.
#[must_use]
pub(crate) fn get_parameters(resource: &ResourceDef) -> Vec<Value> {
    let mut parameters = vec![fields_parameter(resource)];
    parameters.extend(show_reveal_parameters(resource));
    parameters
}

#[must_use]
pub(crate) fn get_description(resource: &ResourceDef, label: &str) -> String {
    if has_sensitive(resource) {
        format!(
            "Returns one {label}. Query parameters are `fields`, `reveal`, and `reveal_sensitive`. {}",
            sensitive_read_note()
        )
    } else {
        format!("Returns one {label}. Query parameters are `fields`, `reveal`, and `reveal_sensitive`.")
    }
}

fn get_operation(resource: &ResourceDef, names: &Names) -> Value {
    let bad_request = "invalid_query_param. A single record accepts `fields`, `reveal` and `reveal_sensitive`.";
    let mut responses = auth_responses(&[(ErrorCode::BadRequest, bad_request)]);
    responses.insert("404".into(), ref_response("NotFound"));
    responses.insert("200".into(), json_api("One record.", &names.schema("Document")));

    json!({
        "operationId": format!("get{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Get {}", names.singular_phrase()),
        "description": get_description(resource, &names.label_singular),
        "security": security(resource),
        "parameters": get_parameters(resource),
        "responses": responses,
    })
}

fn create_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = write_error_responses(resource);
    responses.insert("201".into(), created(&resource.name, names));

    json!({
        "operationId": format!("create{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Create {}", names.singular_phrase()),
        "description": format!(
            "Creates {}. Requires `Content-Type: application/vnd.api+json`.",
            names.singular_phrase()
        ),
        "security": security(resource),
        "requestBody": body_with_example(
            &format!("Create{}Request", names.singular_pascal),
            write_document(resource, false, false),
        ),
        "responses": responses,
    })
}

fn replace_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = write_responses(resource);
    responses.insert("200".into(), json_api("Replaced record.", &names.schema("Document")));

    json!({
        "operationId": format!("replace{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Replace {}", names.singular_phrase()),
        "description": "Replaces the record. Omitted fields without a default are cleared. Omitted fields the caller cannot read or write keep their values. Requires `Content-Type: application/vnd.api+json`.",
        "security": security(resource),
        "requestBody": body_with_example(
            &format!("Replace{}Request", names.singular_pascal),
            write_document(resource, true, false),
        ),
        "responses": responses,
    })
}

fn patch_operation(resource: &ResourceDef, names: &Names) -> Value {
    let mut responses = write_responses(resource);
    responses.insert("200".into(), json_api("Updated record.", &names.schema("Document")));

    json!({
        "operationId": format!("update{}", names.singular_pascal),
        "tags": [names.plural_pascal],
        "summary": format!("Update {}", names.singular_phrase()),
        "description": "Merges the attributes sent. At least one attribute is required. Requires `Content-Type: application/vnd.api+json`.",
        "security": security(resource),
        "requestBody": body_with_example(
            &format!("Update{}Request", names.singular_pascal),
            write_document(resource, true, true),
        ),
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

fn write_responses(resource: &ResourceDef) -> Map<String, Value> {
    let mut responses = write_error_responses(resource);
    responses.insert("404".into(), ref_response("NotFound"));
    responses
}

fn write_error_responses(resource: &ResourceDef) -> Map<String, Value> {
    let mut responses = auth_responses(&[
        (ErrorCode::BadRequest, "bad_request or invalid_json."),
        (
            ErrorCode::UnsupportedMediaType,
            "writes require Content-Type: application/vnd.api+json.",
        ),
        (
            ErrorCode::Unprocessable,
            "unknown_field, required, invalid_type, or invalid_value.",
        ),
    ]);
    let field = resource
        .fields
        .iter()
        .find(|field| field.unique)
        .map(|field| field.name.as_str())
        .unwrap_or("id");
    responses.insert(
        "409".into(),
        json!({
            "description": "type_mismatch or conflict.",
            "content": {
                "application/vnd.api+json": {
                    "schema": { "$ref": "#/components/schemas/ErrorDocument" },
                    "example": error_document(
                        "409",
                        "conflict",
                        "Conflict",
                        &conflict_detail(&resource.name, field),
                        None,
                    ),
                }
            }
        }),
    );
    responses
}

fn write_document(resource: &ResourceDef, with_id: bool, patch: bool) -> Value {
    let mut attributes = Map::new();
    if patch {
        if let Some(field) = resource
            .fields
            .iter()
            .find(|field| field.required)
            .or_else(|| resource.fields.first())
        {
            attributes.insert(field.name.clone(), attribute_example(field));
        }
    } else {
        for field in &resource.fields {
            if field.required || field.default_value.is_some() {
                attributes.insert(
                    field.name.clone(),
                    field.default_value.clone().unwrap_or_else(|| attribute_example(field)),
                );
            }
        }
    }

    let mut data = Map::new();
    data.insert("type".into(), json!(resource.name));
    if with_id {
        data.insert("id".into(), json!(EXAMPLE_UUID));
    }
    data.insert("attributes".into(), Value::Object(attributes));
    json!({ "data": data })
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
    UnsupportedMediaType,
    Unprocessable,
    TooManyRequests,
}

impl ErrorCode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "400",
            Self::Unauthenticated => "401",
            Self::Forbidden => "403",
            Self::NotFound => "404",
            Self::UnsupportedMediaType => "415",
            Self::Unprocessable => "422",
            Self::TooManyRequests => "429",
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
            Self::UnsupportedMediaType => error_document(
                "415",
                "unsupported_media_type",
                "Unsupported Media Type",
                "writes require Content-Type: application/vnd.api+json",
                None,
            ),
            Self::Unprocessable => error_document(
                "422",
                "required",
                "Unprocessable Entity",
                "`title` is required",
                Some(json!({ "pointer": "/data/attributes/title" })),
            ),
            Self::TooManyRequests => error_document(
                "429",
                "too_many_requests",
                "Too Many Requests",
                "Too Many Attempts.",
                None,
            ),
        }
    }
}

fn shared_responses(example_resource: Option<&ResourceDef>) -> Map<String, Value> {
    let mut responses = Map::with_capacity(8);
    let conflict_example = example_resource.map_or_else(
        || "a posts record already holds that value for unique field(s) `slug`".to_string(),
        |resource| {
            let field = resource
                .fields
                .iter()
                .find(|field| field.unique)
                .map(|field| field.name.as_str())
                .unwrap_or("id");
            conflict_detail(&resource.name, field)
        },
    );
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
        json!({
            "description": "A unique value is already taken, or `data.type` / `data.id` does not match.",
            "content": {
                "application/vnd.api+json": {
                    "schema": { "$ref": "#/components/schemas/ErrorDocument" },
                    "example": error_document("409", "conflict", "Conflict", &conflict_example, None),
                }
            }
        }),
    );
    responses.insert(
        "UnsupportedMediaType".into(),
        error_body(
            "POST, PUT, and PATCH `/v1/{resource}` require `Content-Type: application/vnd.api+json`.",
            ErrorCode::UnsupportedMediaType,
        ),
    );
    responses.insert(
        "JsonUnsupportedMediaType".into(),
        json!({
            "description": "`/api` writes with a body require a JSON Content-Type.",
            "content": {
                "application/vnd.api+json": {
                    "schema": { "$ref": "#/components/schemas/ErrorDocument" },
                    "example": error_document(
                        "415",
                        "unsupported_media_type",
                        "Unsupported Media Type",
                        "Content-Type must be application/json",
                        None,
                    ),
                }
            }
        }),
    );
    responses.insert(
        "UnprocessableEntity".into(),
        error_body("A field value failed validation.", ErrorCode::Unprocessable),
    );
    responses.insert(
        "TooManyRequests".into(),
        error_body(
            "The caller exceeded the rate limit. Code: too_many_requests.",
            ErrorCode::TooManyRequests,
        ),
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

fn body_with_example(schema: &str, example: Value) -> Value {
    json!({
        "required": true,
        "content": {
            "application/vnd.api+json": {
                "schema": { "$ref": format!("#/components/schemas/{schema}") },
                "example": example,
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
    let mut parameters = Vec::with_capacity(7 + (resource.fields.len() + 3) * Op::ALL.len());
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
    parameters.extend(reveal_parameters(resource));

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
        if is_filter_advertised(column, op) {
            parameters.push(filter_parameter(column, op));
        }
    }
}

fn is_filter_advertised(column: &Column, op: Op) -> bool {
    if let Column::Field(field) = column
        && field.sensitive
        && !matches!(op, Op::IsNull | Op::IsNotNull)
    {
        return false;
    }

    query::operator_allowed(column, op)
}

fn sort_values(resource: &ResourceDef) -> Vec<String> {
    let sortable = resource.fields.iter().filter(|field| field.sortable).count();
    let mut values = Vec::with_capacity((3 + sortable) * 2);

    for name in ["id", "created_at", "updated_at"] {
        push_sort(&mut values, name);
    }
    for field in &resource.fields {
        if field.sortable && !field.sensitive {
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

fn reveal_parameters(resource: &ResourceDef) -> Vec<Value> {
    if !has_sensitive(resource) {
        return Vec::new();
    }

    show_reveal_parameters(resource)
}

fn show_reveal_parameters(_resource: &ResourceDef) -> Vec<Value> {
    vec![
        reveal_parameter("reveal"),
        reveal_parameter("reveal_sensitive"),
        reveal_header(),
    ]
}

fn reveal_parameter(name: &str) -> Value {
    json!({
        "name": name,
        "in": "query",
        "description": "Set `true` or `1` to return plaintext for sensitive fields. Charter ignores this unless the caller can read the field and `CHARTER_REVEAL_SECRETS=true`. `reveal` and `reveal_sensitive` are aliases.",
        "schema": { "type": "string", "enum": ["true", "1"], "examples": ["true"] }
    })
}

fn reveal_header() -> Value {
    json!({
        "name": "X-Reveal-Secrets",
        "in": "header",
        "description": "Set `true` or `1` to return plaintext for sensitive fields. Charter ignores this unless the caller can read the field and `CHARTER_REVEAL_SECRETS=true`.",
        "schema": { "type": "string", "enum": ["true", "1"], "examples": ["true"] }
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
                    "description": "Requires a JSON Content-Type. Rate limited to 10 requests per minute.",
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
                        "415": { "$ref": "#/components/responses/JsonUnsupportedMediaType" },
                        "422": { "$ref": "#/components/responses/UnprocessableEntity" },
                        "429": { "$ref": "#/components/responses/TooManyRequests" },
                    }
                },
                "delete": {
                    "tags": ["Auth"],
                    "operationId": "revokeToken",
                    "summary": "Revoke the Bearer access token",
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
                    "summary": "Revoke the Bearer access token",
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
                    "summary": "Issue an access token for the current web session after SSO",
                    "description": "Requires a web session cookie from the SSO/login UI. CSRF applies. Rate limited to 10 requests per minute. A body without a JSON Content-Type returns 415.",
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
                        "415": { "$ref": "#/components/responses/JsonUnsupportedMediaType" },
                        "429": { "$ref": "#/components/responses/TooManyRequests" },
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
                    "description": "Requires a JSON Content-Type. Rate limited to 10 requests per minute.",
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
                        "415": { "$ref": "#/components/responses/JsonUnsupportedMediaType" },
                        "422": { "$ref": "#/components/responses/UnprocessableEntity" },
                        "429": { "$ref": "#/components/responses/TooManyRequests" },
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
            "summary": "Update the authenticated user's name or email",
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
                "415": { "$ref": "#/components/responses/JsonUnsupportedMediaType" },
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
                    "description": "Changes the authenticated user's password. Rate limited to 10 requests per minute. A wrong `current_password` returns 422. 401 means the bearer token is missing, invalid, expired, or revoked. A body without a JSON Content-Type returns 415.",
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
                        "415": { "$ref": "#/components/responses/JsonUnsupportedMediaType" },
                        "429": { "$ref": "#/components/responses/TooManyRequests" },
                        "422": {
                            "description": "Validation failed, including a wrong current password.",
                            "content": {
                                "application/vnd.api+json": {
                                    "schema": { "$ref": "#/components/schemas/ErrorDocument" },
                                    "example": error_document(
                                        "422",
                                        "invalid",
                                        "Unprocessable Entity",
                                        "current password is incorrect",
                                        Some(json!({ "pointer": "/current_password" })),
                                    ),
                                }
                            }
                        },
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
