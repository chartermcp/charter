use std::collections::{HashMap, HashSet};

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::rules::{self, max_length, one_of, required_str};
use validation::{Document, ErrorDocument, Valid, Validate, ValidationErrors, Validator};

use crate::AppState;
use crate::context::ResourceContext;
use crate::handlers::list_query::{self, ListOptions};
use crate::handlers::read_helpers::to_resource_object;
use crate::handlers::sideload::{self, Sideload, SideloadError};

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection, honoring the documented
/// `?_limit / _offset / _sort / fields / field__op=value / include=path[,…]`
/// grammar and projecting attributes to the role-allowed fields (and, if
/// the request narrows it further via `?fields=`, to that intersection).
pub(crate) async fn index(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let resource_name = ctx.resource.name.as_str();
    let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());

    let db_opts = opts.to_db();
    let rows = match state.client.list_filtered(resource_name, &db_opts).await {
        Ok(r) => r,
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "list failed");
            return internal_error("failed to list records");
        }
    };
    let total = match state.client.count_filtered(resource_name, &db_opts).await {
        Ok(n) => n,
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "count failed");
            return internal_error("failed to count records");
        }
    };

    let sideload = match resolve_includes(&state, &ctx, &opts, &rows).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let data: Vec<Value> = rows
        .into_iter()
        .map(|r| build_object(resource_name, r, &attribute_fields, &sideload.by_parent))
        .collect();
    let meta = pagination_meta(opts.limit, opts.offset, total);
    finalize(Value::Array(data), sideload.included, Some(meta)).into_response()
}

/// `GET /v1/{resource}/{id}` — fetch a single record as a JSON:API resource,
/// projected to the caller-allowed fields. Accepts the same `?include=`
/// grammar as `index`; other query params (sort, limit, etc.) are parsed
/// for envelope consistency but have no effect on a single-row read.
pub(crate) async fn show(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Path((_, id)): Path<(String, Uuid)>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let resource_name = ctx.resource.name.as_str();
    let row = match state.client.get(resource_name, id).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            return ErrorDocument::single(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "Not Found",
                "record not found",
            )
            .into_response_with(StatusCode::NOT_FOUND);
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, id = %id, "get failed");
            return internal_error("failed to get record");
        }
    };

    let sideload = match resolve_includes(&state, &ctx, &opts, std::slice::from_ref(&row)).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let data = build_object(resource_name, row, &ctx.allowed_fields, &sideload.by_parent);
    finalize(data, sideload.included, None).into_response()
}

async fn resolve_includes(
    state: &AppState,
    ctx: &ResourceContext,
    opts: &ListOptions,
    rows: &[Record],
) -> Result<Sideload, Response> {
    if opts.include.is_empty() {
        return Ok(Sideload {
            by_parent: HashMap::new(),
            included: Vec::new(),
        });
    }
    // We deliberately call the resolver even when `rows` is empty so that
    // include-permission validation runs and an unreadable include target
    // yields a 400 rather than slipping through as a silent 200 [].
    match sideload::resolve(state, ctx, rows, &opts.include, &ctx.role).await {
        Ok(s) => Ok(s),
        Err(SideloadError::BadRequest(errors)) => {
            Err(ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST))
        }
        Err(SideloadError::Internal(detail)) => {
            tracing::error!(detail = %detail, "include resolve failed");
            Err(internal_error("failed to resolve includes"))
        }
    }
}

fn build_object(
    resource_name: &str,
    record: Record,
    attribute_fields: &[FieldRow],
    by_parent: &HashMap<Uuid, Map<String, Value>>,
) -> Value {
    let id = record.id;
    let mut obj = to_resource_object(resource_name, record, attribute_fields);
    if let Some(rels) = by_parent.get(&id)
        && let Value::Object(map) = &mut obj
    {
        map.insert("relationships".to_owned(), Value::Object(rels.clone()));
    }
    obj
}

fn finalize(data: Value, included: Vec<Value>, meta: Option<Value>) -> Document<Value> {
    let mut doc = Document::new(data);
    if !included.is_empty() {
        doc = doc.with_included(included);
    }
    if let Some(meta) = meta {
        doc = doc.with_meta(meta);
    }
    doc
}

/// Pagination state for a JSON:API list response.
///
/// `total` is the count of rows matching the query's filters, ignoring
/// `_limit`/`_offset`, so clients can drive a paged UI from a single request.
/// `pages` is reported as at least 1 even when `total == 0` so that
/// `currentPage <= pages` always holds.
fn pagination_meta(limit: i64, offset: i64, total: i64) -> Value {
    let pages = if limit > 0 {
        ((total + limit - 1) / limit).max(1)
    } else {
        1
    };
    let current_page = if limit > 0 { offset / limit + 1 } else { 1 };
    json!({
        "limit": limit,
        "offset": offset,
        "total": total,
        "pages": pages,
        "currentPage": current_page,
    })
}

fn internal_error(detail: &'static str) -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Internal Server Error",
        detail,
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

/// Narrow `allowed_fields` to those explicitly requested via `?fields=...`,
/// preserving the order from the registry (not the request). When no
/// `fields` param was given, the full allowed set is returned.
fn select_attribute_fields(allowed: &[FieldRow], requested: Option<&[String]>) -> Vec<FieldRow> {
    let Some(requested) = requested else {
        return allowed.to_vec();
    };
    let want: HashSet<&str> = requested.iter().map(String::as_str).collect();
    allowed
        .iter()
        .filter(|f| want.contains(f.name.as_str()))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// POST /v1/{resource}
// ---------------------------------------------------------------------------

/// JSON:API request envelope for `POST /v1/{resource}`:
///
/// ```json
/// { "data": { "type": "<resource>", "attributes": { ... } } }
/// ```
///
/// `Validate` is a no-op because the meaningful checks (required, type-shape,
/// enum membership) depend on the per-request `ResourceContext` and are run
/// in the handler.
#[derive(Debug, Deserialize)]
pub(crate) struct StoreRequest {
    pub data: StoreData,
}

/// JSON:API resource object envelope for `POST /v1/{resource}`. The named
/// fields cover every member the JSON:API spec permits in a resource object
/// (`type`, `id`, `lid`, `attributes`, `relationships`, `links`, `meta`) so a
/// well-formed client request is never wrongly flagged as malformed. Anything
/// else falls into `extras` via `#[serde(flatten)]` and is surfaced as a
/// per-key `unknown_field` validation error pointing at `/data/<key>`.
#[derive(Debug, Deserialize)]
pub(crate) struct StoreData {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub attributes: Map<String, Value>,
    // The remaining JSON:API envelope members are accepted (so we don't flag
    // them as unknown) but not consumed by this handler yet.
    #[allow(dead_code)]
    pub id: Option<Value>,
    #[allow(dead_code)]
    pub lid: Option<Value>,
    #[allow(dead_code)]
    pub relationships: Option<Value>,
    #[allow(dead_code)]
    pub links: Option<Value>,
    #[allow(dead_code)]
    pub meta: Option<Value>,
    /// Catch-all for envelope members the JSON:API spec doesn't define. The
    /// handler emits an `unknown_field` error for each entry.
    #[serde(flatten)]
    pub extras: Map<String, Value>,
}

impl Validate for StoreRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

/// `POST /v1/{resource}` — create a single record. The body is parsed as a
/// JSON:API document, projected to the caller-allowed fields, validated
/// against each field's declared `field_type`, `required`, and `enum_values`,
/// then inserted via the shared `Client`. Returns the freshly-created
/// resource object with status 201.
pub(crate) async fn store(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    if let Some(type_name) = body.data.type_name.as_deref() {
        if type_name != resource_name {
            return ErrorDocument::single(
                StatusCode::CONFLICT,
                "TYPE_MISMATCH",
                "Conflict",
                format!("`data.type` must be `{resource_name}`"),
            )
            .into_response_with(StatusCode::CONFLICT);
        }
    }

    let attributes = match project_and_validate(
        &body.data.attributes,
        &body.data.extras,
        &ctx.allowed_fields,
    ) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    match state
        .client
        .insert(resource_name, &Value::Object(attributes))
        .await
    {
        Ok(record) => {
            let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
            Document::new(data).into_response_with(StatusCode::CREATED)
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "insert failed");
            internal_error("failed to create record")
        }
    }
}

/// Validate the JSON:API envelope and the resource attributes together,
/// aggregating every failure into one response.
///
/// - `envelope_extras`: members of `data` that aren't JSON:API standard (i.e.
///   anything other than `type`/`id`/`lid`/`attributes`/`relationships`/
///   `links`/`meta`). Each is flagged as `unknown_field` with pointer
///   `/data/<key>`.
/// - `attributes` ∩ `allowed_fields`: attributes outside the role+action's
///   allowed set are flagged as `unknown_field` at `/data/attributes/<key>`.
/// - For each allowed field, run required + type-shape + declared rules,
///   returning a projected map ready to persist as the JSONB `data` column.
fn project_and_validate(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    // Envelope-level unknowns get absolute pointers (`/data/<key>`) so the
    // client knows the problem is the JSON:API envelope, not the attributes.
    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for key in attributes.keys() {
        if !allowed_names.contains(key.as_str()) {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
        }
    }

    for field in allowed_fields {
        match attributes.get(&field.name) {
            None | Some(Value::Null) => {
                if field.required && !has_default(field) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                validate_field_value(&mut v, field, value);
                out.insert(field.name.clone(), value.clone());
            }
        }
    }

    v.finish().map(|()| out)
}

/// Build the absolute JSON pointer `/data/<key>` with RFC 6901 escaping for
/// `~` and `/` inside the key. Used when reporting envelope-level errors,
/// where the `/data/attributes/` prefix applied by [`field_to_pointer`] would
/// be wrong.
fn data_pointer_for(key: &str) -> String {
    let mut out = String::with_capacity("/data/".len() + key.len());
    out.push_str("/data/");
    for c in key.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

/// A field has a usable default when `default_value` is `Some(non-null)`.
/// The YAML sync stores `Value::Null` in the JSONB column for fields without
/// a declared default, so `Option::is_none()` alone is not enough — it would
/// treat every field as having a default and skip the `required` check.
const fn has_default(field: &FieldRow) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn validate_field_value(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    match field.field_type.as_str() {
        "string" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if field.required {
                if let Err((code, msg)) = required_str(s) {
                    v.push(name, code, msg);
                }
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        "text" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        "number" if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        "boolean" if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        "datetime" | "timestamp" if !value.is_string() => {
            v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
            return;
        }
        "uuid" | "relation" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        "enum" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = field
                .enum_values
                .as_ref()
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        // `json` accepts any shape; unknown types pass through untouched.
        _ => {}
    }
    apply_declared_validations(v, field, value);
}

/// Run the per-field declarative `validations` rules (`minLength`, `integer`,
/// `min`, `max`, …) loaded from the field's `validations` JSONB. Skips when
/// the value's JSON shape doesn't match the rule (e.g. `minLength` on a
/// number) — the type-specific check above already reported that.
fn apply_declared_validations(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    let Some(arr) = field.validations.as_ref().and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        match rule_name {
            "minLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(min) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`minLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = rules::min_length(s, min) {
                    v.push(name, code, msg);
                }
            }
            "maxLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(max) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`maxLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = max_length(s, max) {
                    v.push(name, code, msg);
                }
            }
            "integer" => {
                let Some(n) = value.as_f64() else { continue };
                if let Err((code, msg)) = rules::integer(n) {
                    v.push(name, code, msg);
                }
            }
            "min" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`min` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "max" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`max` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::max(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "pattern" => {
                v.push(
                    name,
                    "invalid_rule",
                    "`pattern` validation is not yet implemented",
                );
            }
            other => {
                v.push(
                    name,
                    "invalid_rule",
                    format!("unknown validation rule `{other}`"),
                );
            }
        }
    }
}

fn rule_usize(obj: &Map<String, Value>) -> Option<usize> {
    let n = obj.get("value")?.as_u64()?;
    usize::try_from(n).ok()
}
