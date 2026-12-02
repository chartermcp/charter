//! Try-it fields derived from one `OpenAPI` operation.
//!
//! The prepare procedure walks the same spec, so a posted name that is not in
//! this list is rejected. A token is never one of the names.

use serde_json::Value;

use crate::build;
use crate::example;
use crate::model::{AuthHint, BodyShape, ControlKind, FormField, TryForm};

const JSONAPI: &str = openapi::JSONAPI_MEDIA_TYPE;
const JSON: &str = "application/json";
const CSV: &str = "text/csv";

/// Text fields at least this long render as a textarea. Charter `text`
/// columns declare `maxLength: 65536`.
const TEXTAREA_MIN_LENGTH: u64 = 1000;

/// Semantic `content_type` hints documented on field definitions.
///
/// The registry stores any short string. This is the set the config examples
/// call the allowed values, so the try-it form can offer them as a dropdown.
const CONTENT_TYPES: &[&str] = &[
    "plain_text",
    "rich_text",
    "markdown",
    "code",
    "first_name",
    "last_name",
    "full_name",
    "username",
    "email",
    "url",
    "phone",
    "color",
    "currency",
    "percentage",
    "age",
    "quantity",
    "rating",
    "image_url",
    "file_url",
    "avatar_url",
    "slug",
    "ip_address",
    "address",
    "city",
    "state",
    "zip_code",
    "latitude",
    "longitude",
    "country_code",
    "language_code",
    "company_name",
    "job_title",
    "description",
    "mime_type",
    "cron_expression",
    "semantic_version",
];

/// Build the try-it form for one operation.
///
/// `anonymous_ok` is the resource's `allow_anonymous_access` flag. Auth and
/// registry callers pass `false`; `/v1` routes have no `OpenAPI` security
/// block, so the flag is what marks them as bearer-protected.
pub(crate) fn try_form(
    spec: &Value,
    method: &str,
    path: &str,
    op: &Value,
    anonymous_ok: bool,
) -> TryForm {
    let mut path_fields = Vec::new();
    let mut query_fields = Vec::new();
    if let Some(parameters) = op.get("parameters").and_then(Value::as_array) {
        for parameter in parameters {
            let parameter = resolve_parameter(spec, parameter);
            let Some(location) = parameter.get("in").and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = parameter.get("name").and_then(Value::as_str) else {
                continue;
            };
            let schema = parameter
                .get("schema")
                .map_or(&Value::Null, |schema| resolve(spec, schema));
            let required = parameter
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match location {
                "path" => {
                    push_unique(
                        &mut path_fields,
                        field("path", name, schema, true, spec, false),
                    );
                }
                "query" => push_unique(
                    &mut query_fields,
                    field("query", name, schema, required, spec, false),
                ),
                // Header and cookie parameters are not form fields.
                _ => {}
            }
        }
    }
    for name in template_params(path) {
        if path_fields
            .iter()
            .all(|field| field_leaf(&field.name) != name)
        {
            path_fields.push(field(
                "path",
                &name,
                &Value::String(String::new()),
                true,
                spec,
                false,
            ));
        }
    }

    let (body, body_fields) = body_fields(spec, path, op);
    TryForm {
        method: method.to_owned(),
        path: path.to_owned(),
        path_fields,
        query_fields,
        body_fields,
        body,
        auth: auth_hint(path, op, anonymous_ok),
    }
}

/// The control a resolved schema renders. `$ref` should already be followed.
pub(crate) fn control_kind(schema: &Value) -> ControlKind {
    if let Some(options) = enum_strings(schema) {
        if !options.is_empty() {
            return ControlKind::Enum;
        }
    }
    match schema_type(schema) {
        Some("boolean") => ControlKind::Boolean,
        Some("integer" | "number") => ControlKind::Number,
        Some("array" | "object") | None => ControlKind::TextArea,
        Some("string") => string_kind(schema),
        Some(_) => ControlKind::Text,
    }
}

fn string_kind(schema: &Value) -> ControlKind {
    if max_length(schema).is_some_and(|len| len >= TEXTAREA_MIN_LENGTH) {
        return ControlKind::TextArea;
    }
    match schema.get("format").and_then(Value::as_str) {
        Some("email") => ControlKind::Email,
        Some("password") => ControlKind::Password,
        Some("date-time") => ControlKind::DateTime,
        Some("uuid") => ControlKind::Uuid,
        Some(_) | None => ControlKind::Text,
    }
}

fn auth_hint(path: &str, op: &Value, anonymous_ok: bool) -> AuthHint {
    if path == "/api/auth/change-password" {
        return AuthHint::Cookie;
    }
    let secured = op
        .get("security")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    if secured || (path.starts_with("/v1/") && !anonymous_ok) {
        AuthHint::Bearer
    } else {
        AuthHint::Optional
    }
}

fn body_fields(spec: &Value, path: &str, op: &Value) -> (BodyShape, Vec<FormField>) {
    let Some(content) = op
        .get("requestBody")
        .and_then(|body| body.get("content"))
        .and_then(Value::as_object)
    else {
        return (BodyShape::None, Vec::new());
    };
    let body_required = op
        .get("requestBody")
        .and_then(|body| body.get("required"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if let Some(media) = content.get(CSV) {
        let schema = media
            .get("schema")
            .map_or(&Value::Null, |schema| resolve(spec, schema));
        return (
            BodyShape::Csv,
            vec![FormField {
                name: "body:csv".to_owned(),
                label: "CSV".to_owned(),
                kind: ControlKind::TextArea,
                required: body_required,
                placeholder: placeholder("csv", schema),
                hint: "text/csv".to_owned(),
                options: Vec::new(),
                group: None,
                shown_for: None,
            }],
        );
    }

    if let Some(media) = content.get(JSONAPI) {
        let schema = media
            .get("schema")
            .map_or(&Value::Null, |schema| resolve(spec, schema));
        let type_name = schema
            .pointer("/properties/data/properties/type/const")
            .and_then(Value::as_str)
            .map_or_else(|| resource_name_from_path(path), str::to_owned);
        let attributes = schema.pointer("/properties/data/properties/attributes");
        let fields = attributes.map_or_else(Vec::new, |attributes| {
            object_fields(spec, "body", attributes, false, None)
        });
        return (BodyShape::JsonApi { type_name }, fields);
    }

    if let Some(media) = content.get(JSON) {
        let schema = media
            .get("schema")
            .map_or(&Value::Null, |schema| resolve(spec, schema));
        let registry_field = path == "/registry/fields" || path == "/registry/fields/{id}";
        return (
            BodyShape::Json,
            object_fields(
                spec,
                "body",
                schema,
                registry_field,
                registry_body_order(path),
            ),
        );
    }

    (BodyShape::None, Vec::new())
}

/// Property order for a registry write body. The spec map iterates alphabetically.
fn registry_body_order(path: &str) -> Option<&'static [&'static str]> {
    match path {
        "/registry/fields" | "/registry/fields/{id}" => Some(&[
            "name",
            "type",
            "content_type",
            "display_name",
            "description",
            "enum_values",
            "relations",
        ]),
        "/registry/resources" | "/registry/resources/{id}" => Some(&[
            "name",
            "description",
            "enabled",
            "read_only",
            "allow_anonymous_access",
        ]),
        "/registry/permissions" | "/registry/permissions/{id}" => Some(&[
            "resource_id",
            "role",
            "action",
            "fields",
            "filters",
            "checks",
        ]),
        "/registry/webhooks" | "/registry/webhooks/{id}" => Some(&[
            "name",
            "url",
            "event_pattern",
            "enabled",
            "headers",
            "retry_config",
            "field_ids",
        ]),
        "/registry/resources/{resource}/fields"
        | "/registry/resources/{resource}/fields/{field}" => Some(&[
            "field",
            "required",
            "sortable",
            "searchable",
            "unique",
            "default_value",
            "validations",
            "generated_from",
        ]),
        _ => None,
    }
}

fn object_fields(
    spec: &Value,
    prefix: &str,
    schema: &Value,
    registry_field: bool,
    order: Option<&[&str]>,
) -> Vec<FormField> {
    let schema = resolve(spec, schema);
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };
    let required = required_names(schema);
    let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
    if let Some(order) = order {
        names.sort_by_key(|name| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(usize::MAX)
        });
    }
    names
        .into_iter()
        .flat_map(|name| {
            let child = resolve(spec, &properties[name]);
            let is_required = required.iter().any(|item| item == name);
            if registry_field && name == "relations" {
                relation_fields(prefix, &build::resource_names(spec))
            } else {
                vec![field(
                    prefix,
                    name,
                    child,
                    is_required,
                    spec,
                    registry_field,
                )]
            }
        })
        .collect()
}

/// The `relations` object, one control per key the write path accepts.
fn relation_fields(prefix: &str, resources: &[String]) -> Vec<FormField> {
    [
        ("relations.resource", "Resource", "Registered resources"),
        (
            "relations.field",
            "Field",
            "v1 resolves the target row by id",
        ),
        (
            "relations.type",
            "Cardinality",
            "many-to-one, one-to-one, one-to-many, or many-to-many",
        ),
        (
            "relations.name",
            "Include name",
            "Optional alias for ?include=",
        ),
    ]
    .into_iter()
    .map(|(name, label, hint)| relation_field(prefix, name, label, hint, resources))
    .collect()
}

fn relation_field(
    prefix: &str,
    name: &str,
    label: &str,
    hint: &str,
    resources: &[String],
) -> FormField {
    let (kind, placeholder, options) = match name {
        "relations.resource" => (ControlKind::Enum, "", resources.to_vec()),
        "relations.field" => (ControlKind::Enum, "", vec!["id".to_owned()]),
        "relations.type" => (
            ControlKind::Enum,
            "",
            kernel::registry::rules::RELATION_CARDINALITIES
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
        ),
        "relations.name" => (ControlKind::Text, "author", Vec::new()),
        _ => (ControlKind::Text, "", Vec::new()),
    };
    let hint = if name == "relations.resource" && resources.is_empty() {
        "No resources registered yet."
    } else {
        hint
    };
    FormField {
        name: format!("{prefix}:{name}"),
        label: label.to_owned(),
        kind,
        required: false,
        placeholder: placeholder.to_owned(),
        hint: hint.to_owned(),
        options,
        group: Some("Relations".to_owned()),
        shown_for: shown_for_name(name),
    }
}

/// Registry controls that apply to only one field type.
fn shown_for_name(name: &str) -> Option<&'static str> {
    match name {
        "enum_values" => Some("enum"),
        "relations" | "relations.resource" | "relations.field" | "relations.type"
        | "relations.name" => Some("relation"),
        _ => None,
    }
}

fn registry_control(
    name: &str,
    schema: &Value,
    registry_field: bool,
) -> (ControlKind, Vec<String>, String) {
    if registry_field && name == "content_type" {
        return (
            ControlKind::Enum,
            CONTENT_TYPES
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            "Semantic display hint. Optional.".to_owned(),
        );
    }
    let kind = if schema.is_string() {
        ControlKind::Text
    } else {
        control_kind(schema)
    };
    if registry_field && name == "type" && enum_strings(schema).is_none() {
        return (
            ControlKind::Enum,
            kernel::types::FieldType::ALL
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            hint_for(ControlKind::Enum, schema),
        );
    }
    if registry_field && name == "enum_values" {
        let hint = schema
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("JSON array of strings");
        return (
            kind,
            enum_strings(schema).unwrap_or_default(),
            hint.to_owned(),
        );
    }
    (
        kind,
        enum_strings(schema).unwrap_or_default(),
        hint_for(kind, schema),
    )
}

fn field(
    prefix: &str,
    name: &str,
    schema: &Value,
    required: bool,
    spec: &Value,
    registry_field: bool,
) -> FormField {
    let schema = resolve(spec, schema);
    let (kind, options, hint) = registry_control(name, schema, registry_field);
    FormField {
        name: format!("{prefix}:{name}"),
        label: if name == "csv" {
            "CSV".to_owned()
        } else {
            build::humanize(name)
        },
        kind,
        required,
        placeholder: if schema.is_string() {
            String::new()
        } else {
            placeholder(name, schema)
        },
        hint,
        options,
        group: None,
        shown_for: shown_for_name(name),
    }
}

fn hint_for(kind: ControlKind, schema: &Value) -> String {
    match kind {
        ControlKind::DateTime => "date-time".to_owned(),
        ControlKind::Uuid => "uuid".to_owned(),
        ControlKind::TextArea => {
            if schema_type(schema) == Some("string") {
                String::new()
            } else {
                "JSON".to_owned()
            }
        }
        ControlKind::Text
        | ControlKind::Email
        | ControlKind::Password
        | ControlKind::Number
        | ControlKind::Boolean
        | ControlKind::Enum => schema
            .get("description")
            .and_then(Value::as_str)
            .filter(|text| text.len() <= 200)
            .unwrap_or("")
            .to_owned(),
    }
}

fn placeholder(name: &str, schema: &Value) -> String {
    match example::scalar(name, schema) {
        Value::String(text) => text,
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => String::new(),
    }
}

fn required_names(schema: &Value) -> Vec<String> {
    schema
        .get("required")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn schema_type(schema: &Value) -> Option<&str> {
    match schema.get("type") {
        Some(Value::String(kind)) => Some(kind.as_str()),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null"),
        Some(_) | None => None,
    }
}

fn enum_strings(schema: &Value) -> Option<Vec<String>> {
    let values = schema.get("enum")?.as_array()?;
    let mut out = Vec::new();
    for value in values {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Null => {}
            Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
                return None;
            }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn max_length(schema: &Value) -> Option<u64> {
    let value = schema.get("maxLength")?;
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
}

fn resolve<'a>(spec: &'a Value, schema: &'a Value) -> &'a Value {
    let mut current = schema;
    for _ in 0..8 {
        let Some(reference) = current.get("$ref").and_then(Value::as_str) else {
            return current;
        };
        let Some(name) = reference.strip_prefix("#/components/schemas/") else {
            return current;
        };
        match spec.pointer(&format!("/components/schemas/{name}")) {
            Some(next) => current = next,
            None => return current,
        }
    }
    current
}

fn resolve_parameter<'a>(spec: &'a Value, parameter: &'a Value) -> &'a Value {
    let Some(reference) = parameter.get("$ref").and_then(Value::as_str) else {
        return parameter;
    };
    let Some(name) = reference.strip_prefix("#/components/parameters/") else {
        return parameter;
    };
    spec.pointer(&format!("/components/parameters/{name}"))
        .unwrap_or(parameter)
}

fn template_params(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some((_, after_open)) = rest.split_once('{') {
        let Some((name, after)) = after_open.split_once('}') else {
            break;
        };
        if !name.is_empty() && !name.starts_with('*') {
            out.push(name.to_owned());
        }
        rest = after;
    }
    out
}

fn resource_name_from_path(path: &str) -> String {
    path.trim_start_matches("/v1/")
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn push_unique(fields: &mut Vec<FormField>, field: FormField) {
    if fields.iter().all(|existing| existing.name != field.name) {
        fields.push(field);
    }
}

fn field_leaf(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, leaf)| leaf)
}

/// Borrow the field with this posted name.
pub(crate) fn find_field<'a>(form: &'a TryForm, name: &str) -> Option<&'a FormField> {
    form.path_fields
        .iter()
        .chain(form.query_fields.iter())
        .chain(form.body_fields.iter())
        .find(|field| field.name == name)
}

#[cfg(test)]
pub(crate) fn things_spec() -> Value {
    use chrono::Utc;
    use kernel::db::{PermissionRow, ResourceField, ResourceRow};
    use uuid::Uuid;

    let id = Uuid::new_v4();
    let resource = ResourceRow {
        id,
        name: "things".to_owned(),
        description: Some("The things resource.".to_owned()),
        enabled: true,
        read_only: false,
        allow_anonymous_access: false,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    let mut title = ResourceField {
        id: Uuid::new_v4(),
        field_id: Uuid::new_v4(),
        resource_id: id,
        name: "title".to_owned(),
        field_type: "string".to_owned(),
        required: true,
        sortable: true,
        searchable: true,
        is_unique: false,
        display_name: Some("Title".to_owned()),
        description: None,
        content_type: None,
        default_value: None,
        enum_values: None,
        validations: None,
        generated_from: None,
        relations: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    let count = ResourceField {
        name: "count".to_owned(),
        field_type: "number".to_owned(),
        required: false,
        searchable: false,
        display_name: None,
        ..title.clone()
    };
    title.required = true;
    let flag = ResourceField {
        id: Uuid::new_v4(),
        field_id: Uuid::new_v4(),
        name: "flag".to_owned(),
        field_type: "boolean".to_owned(),
        required: false,
        ..count.clone()
    };
    let note = ResourceField {
        id: Uuid::new_v4(),
        field_id: Uuid::new_v4(),
        name: "note".to_owned(),
        field_type: "text".to_owned(),
        required: false,
        ..count.clone()
    };
    let resources = vec![resource];
    let fields = vec![title, count, flag, note];
    let now = Utc::now();
    let permissions = ["create", "update", "delete", "import", "read"]
        .into_iter()
        .map(|action| PermissionRow {
            id: Uuid::new_v4(),
            resource_id: id,
            role: "agent".to_owned(),
            action: action.to_owned(),
            fields: serde_json::json!([]),
            filters: None,
            checks: None,
            created_at: now,
            updated_at: now,
        })
        .collect::<Vec<_>>();
    openapi::build_spec(&resources, &fields, &permissions, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn control_kind_matches_schema_shape() {
        assert_eq!(
            control_kind(&json!({"type": "string", "format": "email"})),
            ControlKind::Email
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "format": "password"})),
            ControlKind::Password
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "format": "date-time"})),
            ControlKind::DateTime
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "format": "uuid"})),
            ControlKind::Uuid
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "maxLength": 65536})),
            ControlKind::TextArea
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "maxLength": 255})),
            ControlKind::Text
        );
        assert_eq!(
            control_kind(&json!({"type": "string", "enum": ["preview", "import"]})),
            ControlKind::Enum
        );
        assert_eq!(
            control_kind(&json!({"type": "number"})),
            ControlKind::Number
        );
        assert_eq!(
            control_kind(&json!({"type": "integer"})),
            ControlKind::Number
        );
        assert_eq!(
            control_kind(&json!({"type": "boolean"})),
            ControlKind::Boolean
        );
        assert_eq!(
            control_kind(&json!({"type": ["string", "null"]})),
            ControlKind::Text
        );
        assert_eq!(control_kind(&json!({})), ControlKind::TextArea);
        assert_eq!(
            control_kind(&json!({"type": "object"})),
            ControlKind::TextArea
        );
        assert_eq!(
            control_kind(&json!({"type": "array"})),
            ControlKind::TextArea
        );
    }

    #[test]
    fn things_create_form_lists_attribute_controls() {
        let spec = things_spec();
        let op = &spec["paths"]["/v1/things"]["post"];
        let form = try_form(&spec, "POST", "/v1/things", op, false);
        assert_eq!(form.auth, AuthHint::Bearer);
        assert_eq!(
            form.body,
            BodyShape::JsonApi {
                type_name: "things".to_owned()
            }
        );
        let title = find_field(&form, "body:title").expect("title");
        assert_eq!(title.kind, ControlKind::Text);
        assert!(title.required);
        let count = find_field(&form, "body:count").expect("count");
        assert_eq!(count.kind, ControlKind::Number);
        assert!(!count.required);
        let flag = find_field(&form, "body:flag").expect("flag");
        assert_eq!(flag.kind, ControlKind::Boolean);
        let note = find_field(&form, "body:note").expect("note");
        assert_eq!(note.kind, ControlKind::TextArea);
        assert!(find_field(&form, "token").is_none());
        assert!(find_field(&form, "authorization").is_none());
    }

    #[test]
    fn import_is_one_csv_textarea_plus_action() {
        let spec = things_spec();
        let op = &spec["paths"]["/v1/things/import"]["post"];
        let form = try_form(&spec, "POST", "/v1/things/import", op, false);
        assert_eq!(form.body, BodyShape::Csv);
        assert_eq!(form.body_fields.len(), 1);
        assert_eq!(form.body_fields[0].name, "body:csv");
        assert_eq!(form.body_fields[0].kind, ControlKind::TextArea);
        let action = find_field(&form, "query:action").expect("action");
        assert_eq!(action.kind, ControlKind::Enum);
        assert!(action.required);
        assert_eq!(
            action.options,
            vec!["preview".to_owned(), "import".to_owned()]
        );
    }

    #[test]
    fn change_password_is_cookie_only_and_token_exchange_is_optional() {
        let spec = things_spec();
        let change = &spec["paths"]["/api/auth/change-password"]["post"];
        let form = try_form(&spec, "POST", "/api/auth/change-password", change, false);
        assert_eq!(form.auth, AuthHint::Cookie);
        let token = &spec["paths"]["/api/auth/token"]["post"];
        let form = try_form(&spec, "POST", "/api/auth/token", token, false);
        assert_eq!(form.auth, AuthHint::Optional);
        assert_eq!(form.body, BodyShape::Json);
        assert_eq!(
            find_field(&form, "body:email").map(|field| field.kind),
            Some(ControlKind::Email)
        );
        assert_eq!(
            find_field(&form, "body:password").map(|field| field.kind),
            Some(ControlKind::Password)
        );
    }

    #[test]
    fn anonymous_resource_list_does_not_require_a_token() {
        let spec = things_spec();
        let op = &spec["paths"]["/v1/things"]["get"];
        let form = try_form(&spec, "GET", "/v1/things", op, true);
        assert_eq!(form.auth, AuthHint::Optional);
        assert!(find_field(&form, "query:_limit").is_some());
    }

    #[test]
    fn registry_field_form_offers_content_types_and_relation_steps() {
        let spec = openapi::build_spec(&[], &[], &[], true);
        let op = &spec["paths"]["/registry/fields"]["post"];
        let form = try_form(&spec, "POST", "/registry/fields", op, false);

        let content_type = find_field(&form, "body:content_type").expect("content type");
        assert_eq!(content_type.kind, ControlKind::Enum);
        assert!(!content_type.required);
        assert!(
            content_type
                .options
                .iter()
                .any(|option| option == "markdown")
        );
        assert!(
            content_type
                .options
                .iter()
                .any(|option| option == "plain_text")
        );

        assert!(find_field(&form, "body:relations").is_none());
        let enum_values = find_field(&form, "body:enum_values").expect("enum values");
        assert_eq!(enum_values.shown_for, Some("enum"));
        let resource = find_field(&form, "body:relations.resource").expect("resource");
        assert_eq!(resource.shown_for, Some("relation"));
        assert_eq!(resource.group.as_deref(), Some("Relations"));
        assert_eq!(resource.kind, ControlKind::Enum);
        assert_eq!(resource.options, Vec::<String>::new());
        assert_eq!(resource.hint, "No resources registered yet.");

        let listed = openapi::build_spec(
            &[named_resource("properties"), named_resource("lists")],
            &[],
            &[],
            true,
        );
        let listed_form = try_form(
            &listed,
            "POST",
            "/registry/fields",
            &listed["paths"]["/registry/fields"]["post"],
            false,
        );
        let listed_resource =
            find_field(&listed_form, "body:relations.resource").expect("listed resource");
        assert_eq!(
            listed_resource.options,
            vec!["lists".to_owned(), "properties".to_owned()]
        );
        let target = find_field(&form, "body:relations.field").expect("field");
        assert_eq!(target.options, vec!["id".to_owned()]);
        let cardinality = find_field(&form, "body:relations.type").expect("cardinality");
        assert_eq!(
            cardinality.options,
            vec![
                "many-to-one".to_owned(),
                "one-to-one".to_owned(),
                "one-to-many".to_owned(),
                "many-to-many".to_owned(),
            ]
        );
        assert_eq!(cardinality.shown_for, Some("relation"));
        let include_name = find_field(&form, "body:relations.name").expect("include name");
        assert_eq!(include_name.shown_for, Some("relation"));
        assert_eq!(
            find_field(&form, "body:type").expect("type").shown_for,
            None
        );
        assert_eq!(
            find_field(&form, "body:name").expect("name").shown_for,
            None
        );
        assert_eq!(
            body_leaf_names(&form),
            [
                "name",
                "type",
                "content_type",
                "display_name",
                "description",
                "enum_values",
                "relations.resource",
                "relations.field",
                "relations.type",
                "relations.name",
            ]
        );

        let update = &spec["paths"]["/registry/fields/{id}"]["patch"];
        let update_form = try_form(&spec, "PATCH", "/registry/fields/{id}", update, false);
        let field_type = find_field(&update_form, "body:type").expect("type");
        assert_eq!(field_type.kind, ControlKind::Enum);
        assert!(field_type.options.iter().any(|option| option == "relation"));
        assert_eq!(field_type.shown_for, None);
        assert!(!field_type.required);
        assert_eq!(
            find_field(&update_form, "body:enum_values")
                .expect("enum values")
                .shown_for,
            Some("enum")
        );
        assert_eq!(
            find_field(&update_form, "body:relations.resource")
                .expect("resource")
                .shown_for,
            Some("relation")
        );
        assert_eq!(
            body_leaf_names(&update_form),
            [
                "type",
                "content_type",
                "display_name",
                "description",
                "enum_values",
                "relations.resource",
                "relations.field",
                "relations.type",
                "relations.name",
            ]
        );
    }

    #[test]
    fn registry_write_forms_follow_fill_order() {
        let spec = openapi::build_spec(&[], &[], &[], true);
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "POST",
                "/registry/resources",
                &[
                    "name",
                    "description",
                    "enabled",
                    "read_only",
                    "allow_anonymous_access",
                ],
            ),
            (
                "PATCH",
                "/registry/resources/{id}",
                &[
                    "description",
                    "enabled",
                    "read_only",
                    "allow_anonymous_access",
                ],
            ),
            (
                "POST",
                "/registry/permissions",
                &[
                    "resource_id",
                    "role",
                    "action",
                    "fields",
                    "filters",
                    "checks",
                ],
            ),
            (
                "POST",
                "/registry/webhooks",
                &[
                    "name",
                    "url",
                    "event_pattern",
                    "enabled",
                    "headers",
                    "retry_config",
                    "field_ids",
                ],
            ),
            (
                "PATCH",
                "/registry/webhooks/{id}",
                &[
                    "url",
                    "event_pattern",
                    "enabled",
                    "headers",
                    "retry_config",
                    "field_ids",
                ],
            ),
            (
                "POST",
                "/registry/resources/{resource}/fields",
                &[
                    "field",
                    "required",
                    "sortable",
                    "searchable",
                    "unique",
                    "default_value",
                    "validations",
                    "generated_from",
                ],
            ),
        ];
        for (method, path, expected) in cases {
            let key = method.to_ascii_lowercase();
            let op = &spec["paths"][path][key.as_str()];
            let form = try_form(&spec, method, path, op, false);
            assert_eq!(body_leaf_names(&form), *expected, "{method} {path}");
        }

        let things = things_spec();
        let op = &things["paths"]["/v1/things"]["post"];
        let form = try_form(&things, "POST", "/v1/things", op, false);
        assert_eq!(body_leaf_names(&form), ["count", "flag", "note", "title"]);
    }

    fn body_leaf_names(form: &TryForm) -> Vec<&str> {
        form.body_fields
            .iter()
            .map(|field| {
                field
                    .name
                    .strip_prefix("body:")
                    .unwrap_or(field.name.as_str())
            })
            .collect()
    }

    fn named_resource(name: &str) -> kernel::db::ResourceRow {
        use chrono::Utc;
        use uuid::Uuid;

        kernel::db::ResourceRow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }
}
