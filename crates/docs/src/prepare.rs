//! Turn a try-it field map into an API request the browser can send.
//!
//! The procedure never sees a token and never calls the API. The returned
//! path is one of the spec's operations, with `{placeholders}` filled in.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;
use topcoat::context::Cx;
use topcoat::runtime::procedure;

use crate::error::DocsError;
use crate::form::{self, find_field};
use crate::loaded::request_loaded;
use crate::model::{AuthHint, BodyShape, ControlKind, TryForm};

/// A request the browser can `fetch` on the same origin.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PreparedCall {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) content_type: String,
    pub(crate) body: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PrepareError {
    UnknownOperation,
    UnknownField(String),
    MissingRequired(String),
    CookieOnly,
    InvalidValue(String),
    BadFields,
}

impl fmt::Display for PrepareError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOperation => formatter.write_str("That operation is not in this API."),
            Self::UnknownField(name) => write!(formatter, "Unknown field `{name}`."),
            Self::MissingRequired(name) => write!(formatter, "Missing required field `{name}`."),
            Self::CookieOnly => formatter.write_str(
                "Change password uses the browser session cookie. The docs token is an API key and is not sent.",
            ),
            Self::InvalidValue(name) => write!(formatter, "Invalid value for `{name}`."),
            Self::BadFields => formatter.write_str("Fields must be a JSON object of strings."),
        }
    }
}

/// Build a call from the live spec.
///
/// `path` is the operation template (`/v1/things/{id}`), not a concrete URL.
/// `fields` is keyed by the names [`form::try_form`] emits. Empty optional
/// values are omitted. Unknown names are rejected, and the error names the
/// field without repeating its value.
pub(crate) fn assemble(
    spec: &Value,
    method: &str,
    path: &str,
    fields: &BTreeMap<String, String>,
) -> Result<PreparedCall, PrepareError> {
    let verb = method.to_ascii_lowercase();
    let Some(op) = spec
        .get("paths")
        .and_then(|paths| paths.get(path))
        .and_then(|item| item.get(&verb))
    else {
        return Err(PrepareError::UnknownOperation);
    };
    let form = form::try_form(spec, method, path, op, false);
    if form.auth == AuthHint::Cookie {
        return Err(PrepareError::CookieOnly);
    }
    for name in fields.keys() {
        if find_field(&form, name).is_none() {
            return Err(PrepareError::UnknownField(name.clone()));
        }
    }
    for field in form
        .path_fields
        .iter()
        .chain(form.query_fields.iter())
        .chain(form.body_fields.iter())
        .filter(|field| field.required)
    {
        let present = fields
            .get(&field.name)
            .is_some_and(|value| !value.is_empty());
        if !present {
            return Err(PrepareError::MissingRequired(field.name.clone()));
        }
    }

    let concrete = fill_path(&form, fields)?;
    let query = query_string(&form, fields)?;
    let path = if query.is_empty() {
        concrete
    } else {
        format!("{concrete}?{query}")
    };
    let (content_type, body) = encode_body(&form, fields)?;
    Ok(PreparedCall {
        method: form.method,
        path,
        content_type,
        body,
    })
}

fn fill_path(form: &TryForm, fields: &BTreeMap<String, String>) -> Result<String, PrepareError> {
    let mut path = form.path.clone();
    for field in &form.path_fields {
        let value = fields
            .get(&field.name)
            .map(String::as_str)
            .unwrap_or_default();
        if value.is_empty() {
            return Err(PrepareError::MissingRequired(field.name.clone()));
        }
        let token = format!("{{{}}}", field_leaf(&field.name));
        path = path.replace(&token, &encode_component(value));
    }
    if path.contains('{') {
        return Err(PrepareError::UnknownOperation);
    }
    Ok(path)
}

fn query_string(form: &TryForm, fields: &BTreeMap<String, String>) -> Result<String, PrepareError> {
    let mut pairs = Vec::new();
    for field in &form.query_fields {
        let Some(value) = fields.get(&field.name) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let encoded = match field.kind {
            ControlKind::Enum => {
                if !field.options.iter().any(|option| option == value) {
                    return Err(PrepareError::InvalidValue(field.name.clone()));
                }
                encode_component(value)
            }
            ControlKind::Number => {
                parse_number(&field.name, value)?;
                encode_component(value)
            }
            ControlKind::Boolean => {
                parse_bool(&field.name, value)?;
                encode_component(value)
            }
            ControlKind::Text
            | ControlKind::Email
            | ControlKind::Password
            | ControlKind::DateTime
            | ControlKind::Uuid
            | ControlKind::TextArea => encode_component(value),
        };
        pairs.push(format!(
            "{}={encoded}",
            encode_component(field_leaf(&field.name))
        ));
    }
    Ok(pairs.join("&"))
}

fn encode_body(
    form: &TryForm,
    fields: &BTreeMap<String, String>,
) -> Result<(String, String), PrepareError> {
    match &form.body {
        BodyShape::None => Ok((String::new(), String::new())),
        BodyShape::Csv => {
            let csv = fields
                .get("body:csv")
                .map(String::as_str)
                .unwrap_or_default();
            Ok(("text/csv".to_owned(), csv.to_owned()))
        }
        BodyShape::Json => {
            let value = json_object(&form.body_fields, fields)?;
            Ok((
                "application/json".to_owned(),
                pretty(&form.body_fields, &value)?,
            ))
        }
        BodyShape::JsonApi { type_name } => {
            let attributes = json_object(&form.body_fields, fields)?;
            let value = serde_json::json!({
                "data": {
                    "type": type_name,
                    "attributes": attributes,
                }
            });
            Ok((
                openapi::JSONAPI_MEDIA_TYPE.to_owned(),
                pretty(&form.body_fields, &value)?,
            ))
        }
    }
}

fn json_object(
    fields: &[crate::model::FormField],
    posted: &BTreeMap<String, String>,
) -> Result<Value, PrepareError> {
    let mut object = serde_json::Map::new();
    for field in fields {
        let Some(raw) = posted.get(&field.name) else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        let key = field_leaf(&field.name);
        insert_path(&mut object, key, json_value(field, raw)?);
    }
    Ok(Value::Object(object))
}

fn json_value(field: &crate::model::FormField, raw: &str) -> Result<Value, PrepareError> {
    match field.kind {
        ControlKind::Number => Ok(Value::Number(parse_number(&field.name, raw)?)),
        ControlKind::Boolean => Ok(Value::Bool(parse_bool(&field.name, raw)?)),
        ControlKind::Enum => {
            if !field.options.iter().any(|option| option == raw) {
                return Err(PrepareError::InvalidValue(field.name.clone()));
            }
            Ok(Value::String(raw.to_owned()))
        }
        ControlKind::TextArea => {
            if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                if parsed.is_object() || parsed.is_array() {
                    return Ok(parsed);
                }
            }
            Ok(Value::String(raw.to_owned()))
        }
        ControlKind::Text
        | ControlKind::Email
        | ControlKind::Password
        | ControlKind::DateTime
        | ControlKind::Uuid => Ok(Value::String(raw.to_owned())),
    }
}

fn parse_number(name: &str, raw: &str) -> Result<serde_json::Number, PrepareError> {
    if let Ok(integer) = raw.parse::<i64>() {
        return Ok(integer.into());
    }
    if let Ok(integer) = raw.parse::<u64>() {
        return Ok(integer.into());
    }
    let float = raw
        .parse::<f64>()
        .map_err(|_| PrepareError::InvalidValue(name.to_owned()))?;
    serde_json::Number::from_f64(float).ok_or_else(|| PrepareError::InvalidValue(name.to_owned()))
}

fn parse_bool(name: &str, raw: &str) -> Result<bool, PrepareError> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(PrepareError::InvalidValue(name.to_owned())),
    }
}

fn pretty(fields: &[crate::model::FormField], value: &Value) -> Result<String, PrepareError> {
    serde_json::to_string_pretty(value).map_err(|_| {
        PrepareError::InvalidValue(
            fields
                .first()
                .map(|field| field.name.clone())
                .unwrap_or_default(),
        )
    })
}

fn field_leaf(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, leaf)| leaf)
}

/// `relations.resource` becomes `{ "relations": { "resource": ... } }`.
fn insert_path(object: &mut serde_json::Map<String, Value>, key: &str, value: Value) {
    let Some((head, tail)) = key.split_once('.') else {
        object.insert(key.to_owned(), value);
        return;
    };
    let child = object
        .entry(head.to_owned())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Value::Object(map) = child {
        insert_path(map, tail, value);
    }
}

/// Percent-encode a path or query component. Unreserved characters stay literal.
fn encode_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

fn parse_fields(raw: &str) -> Result<BTreeMap<String, String>, PrepareError> {
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let value: Value = serde_json::from_str(raw).map_err(|_| PrepareError::BadFields)?;
    let Some(object) = value.as_object() else {
        return Err(PrepareError::BadFields);
    };
    let mut out = BTreeMap::new();
    for (key, item) in object {
        let Some(text) = item.as_str() else {
            return Err(PrepareError::InvalidValue(key.clone()));
        };
        out.insert(key.clone(), text.to_owned());
    }
    Ok(out)
}

/// JSON the browser reads after [`prepare_call`]. `ok` is false when the
/// field map was rejected. The HTTP call still succeeds so the page can show
/// `error` without a token ever having been posted.
fn outcome_json(
    ok: bool,
    method: &str,
    path: &str,
    content_type: &str,
    body: &str,
    error: &str,
) -> String {
    serde_json::json!({
        "ok": ok,
        "method": method,
        "path": path,
        "content_type": content_type,
        "body": body,
        "error": error,
    })
    .to_string()
}

fn lift(err: &DocsError) -> topcoat::Error {
    topcoat::Error::msg(err.to_string())
}

/// `POST /docs/prepare` — method, path template, and a JSON object of field
/// strings in; a JSON object `{ ok, method, path, content_type, body, error }` out.
///
/// There is no token parameter. Topcoat 0.9 procedures return the shared
/// expression vocabulary, so the object is one JSON string.
#[procedure("/docs/prepare")]
pub(crate) async fn prepare_call(
    cx: &Cx,
    method: String,
    path: String,
    fields: String,
) -> topcoat::Result<String> {
    let loaded = request_loaded(cx).await.map_err(lift)?;
    let posted = match parse_fields(&fields) {
        Ok(posted) => posted,
        Err(err) => {
            return Ok(outcome_json(false, "", "", "", "", &err.to_string()));
        }
    };
    match assemble(&loaded.spec, &method, &path, &posted) {
        Ok(call) => Ok(outcome_json(
            true,
            &call.method,
            &call.path,
            &call.content_type,
            &call.body,
            "",
        )),
        Err(err) => Ok(outcome_json(false, "", "", "", "", &err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn jsonapi_create_omits_empty_optionals() {
        let spec = form::things_spec();
        let call = assemble(
            &spec,
            "POST",
            "/v1/things",
            &fields(&[
                ("body:title", "Loft"),
                ("body:count", ""),
                ("body:flag", ""),
                ("body:note", ""),
            ]),
        )
        .expect("create");
        assert_eq!(call.method, "POST");
        assert_eq!(call.path, "/v1/things");
        assert_eq!(call.content_type, openapi::JSONAPI_MEDIA_TYPE);
        let body: Value = serde_json::from_str(&call.body).expect("json");
        assert_eq!(body["data"]["type"], json!("things"));
        assert_eq!(body["data"]["attributes"]["title"], json!("Loft"));
        assert!(body["data"]["attributes"].get("count").is_none());
        assert!(body["data"]["attributes"].get("flag").is_none());
        assert!(body["data"]["attributes"].get("note").is_none());
    }

    #[test]
    fn jsonapi_create_keeps_numbers_bools_and_json_text() {
        let spec = form::things_spec();
        let call = assemble(
            &spec,
            "POST",
            "/v1/things",
            &fields(&[
                ("body:title", "Loft"),
                ("body:count", "3.5"),
                ("body:flag", "false"),
                ("body:note", "{\"a\":1}"),
            ]),
        )
        .expect("create");
        let body: Value = serde_json::from_str(&call.body).expect("json");
        assert_eq!(body["data"]["attributes"]["count"], json!(3.5));
        assert_eq!(body["data"]["attributes"]["flag"], json!(false));
        assert_eq!(body["data"]["attributes"]["note"], json!({"a": 1}));
    }

    #[test]
    fn unknown_field_is_rejected_without_echoing_the_value() {
        let spec = form::things_spec();
        let err = assemble(
            &spec,
            "GET",
            "/v1/things",
            &fields(&[("authorization", "crt_secret"), ("token", "crt_other")]),
        )
        .expect_err("unknown");
        let text = err.to_string();
        assert!(
            text.contains("authorization") || text.contains("token"),
            "{text}"
        );
        assert!(!text.contains("crt_secret"), "{text}");
        assert!(!text.contains("crt_other"), "{text}");
    }

    #[test]
    fn unknown_operation_is_rejected() {
        let spec = form::things_spec();
        let err = assemble(&spec, "GET", "/v1/missing", &BTreeMap::new()).expect_err("missing");
        assert_eq!(err, PrepareError::UnknownOperation);
    }

    #[test]
    fn missing_required_field_is_rejected() {
        let spec = form::things_spec();
        let err = assemble(&spec, "POST", "/v1/things", &BTreeMap::new()).expect_err("required");
        assert_eq!(err, PrepareError::MissingRequired("body:title".to_owned()));
    }

    #[test]
    fn change_password_is_not_prepared() {
        let spec = form::things_spec();
        let err = assemble(&spec, "POST", "/api/auth/change-password", &BTreeMap::new())
            .expect_err("cookie");
        assert_eq!(err, PrepareError::CookieOnly);
    }

    #[test]
    fn list_query_and_encoded_path_stay_on_the_spec() {
        let spec = form::things_spec();
        let call = assemble(
            &spec,
            "GET",
            "/v1/things",
            &fields(&[("query:_limit", "2"), ("query:_offset", "")]),
        )
        .expect("list");
        assert_eq!(call.path, "/v1/things?_limit=2");
        assert!(call.body.is_empty());

        let call = assemble(
            &spec,
            "GET",
            "/v1/things/{id}",
            &fields(&[("path:id", "a/b c")]),
        )
        .expect("show");
        assert_eq!(call.path, "/v1/things/a%2Fb%20c");
    }

    #[test]
    fn import_csv_is_sent_raw() {
        let spec = form::things_spec();
        let call = assemble(
            &spec,
            "POST",
            "/v1/things/import",
            &fields(&[("query:action", "preview"), ("body:csv", "title\nLoft\n")]),
        )
        .expect("import");
        assert_eq!(call.content_type, "text/csv");
        assert_eq!(call.body, "title\nLoft\n");
        assert_eq!(call.path, "/v1/things/import?action=preview");
    }

    #[test]
    fn registry_field_create_nests_relations_and_omits_blanks() {
        let spec = openapi::build_spec(&[named_resource("users")], &[], &[], true);
        let call = assemble(
            &spec,
            "POST",
            "/registry/fields",
            &fields(&[
                ("body:name", "author_id"),
                ("body:type", "relation"),
                ("body:content_type", "plain_text"),
                ("body:relations.resource", "users"),
                ("body:relations.field", "id"),
                ("body:relations.type", "many-to-one"),
                ("body:relations.name", "author"),
            ]),
        )
        .expect("create field");
        let body: Value = serde_json::from_str(&call.body).expect("json");
        assert_eq!(body["type"], json!("relation"));
        assert_eq!(body["content_type"], json!("plain_text"));
        assert_eq!(body["relations"]["resource"], json!("users"));
        assert_eq!(body["relations"]["field"], json!("id"));
        assert_eq!(body["relations"]["type"], json!("many-to-one"));
        assert_eq!(body["relations"]["name"], json!("author"));
        assert!(body.get("enum_values").is_none());

        let plain = assemble(
            &spec,
            "POST",
            "/registry/fields",
            &fields(&[("body:name", "title"), ("body:type", "string")]),
        )
        .expect("string field");
        let body: Value = serde_json::from_str(&plain.body).expect("json");
        assert!(body.get("relations").is_none());
        assert!(body.get("content_type").is_none());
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

    #[test]
    fn invalid_number_does_not_echo_the_text() {
        let spec = form::things_spec();
        let err = assemble(
            &spec,
            "POST",
            "/v1/things",
            &fields(&[("body:title", "Loft"), ("body:count", "nope")]),
        )
        .expect_err("number");
        let text = err.to_string();
        assert!(text.contains("body:count"), "{text}");
        assert!(!text.contains("nope"), "{text}");
    }
}
