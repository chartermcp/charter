//! Parses the generated `OpenAPI` spec (`serde_json::Value`) into the
//! [`crate::model`] view-models the templates render.
//!
//! Pure: `(spec, resources, fields) -> models`. The spec is the source of truth
//! for what's documented; the typed [`ResourceField`]s only supply declaration order
//! and `display_name`. Type/operator handling mirrors `crates/openapi/src/spec.rs` — keep in sync.

use std::collections::{BTreeMap, BTreeSet};

use kernel::db::{ResourceField, ResourceRow};
use serde_json::{Map, Value};

use crate::example;
use crate::model::{
    AuthPageDoc, ErrorResponse, ExampleDoc, FilterGroup, FilterParam, NavItem, OperationDoc,
    PropertyDoc, ResourceDoc, StructuralParam, TocItem,
};

/// JSON:API media type the spec keys request/response content under.
const JSONAPI: &str = "application/vnd.api+json";

/// Canonical operator order for a tidy filter list, sourced from
/// `kernel::db::DbFilterOp::ALL` (also consumed by `operators_for` in openapi/spec.rs).
const OP_ORDER: &[&str] = kernel::db::DbFilterOp::ALL;

/// Structural (non-filter) list query parameters, in display order.
const STRUCTURAL: &[&str] = &["_limit", "_offset", "_sort", "fields", "include"];

/// Each documented operation: (anchor id, label, method, path suffix, verb key).
/// `{r}` is replaced by the resource name. Order is the page/TOC order.
const OPERATIONS: &[(&str, &str, &str, &str, &str)] = &[
    ("list", "List", "GET", "/v1/{r}", "get"),
    ("create", "Create", "POST", "/v1/{r}", "post"),
    ("show", "Fetch", "GET", "/v1/{r}/{id}", "get"),
    ("replace", "Replace", "PUT", "/v1/{r}/{id}", "put"),
    ("update", "Update", "PATCH", "/v1/{r}/{id}", "patch"),
    ("delete", "Delete", "DELETE", "/v1/{r}/{id}", "delete"),
    ("import", "Import", "POST", "/v1/{r}/import", "post"),
];

/// The HTTP methods the auth and registry operation tables use. An enum rather
/// than a `&str` so no table entry can name a verb the spec lookup can't map.
#[derive(Debug, Clone, Copy)]
enum Verb {
    Get,
    Post,
    Patch,
    Delete,
}

impl Verb {
    /// The spec's lowercase key for this verb.
    const fn key(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Patch => "patch",
            Self::Delete => "delete",
        }
    }

    /// The uppercase method shown on the page.
    const fn upper(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// One documented auth operation: (anchor id, label, method, spec path).
/// Paths must match the keys emitted by `crates/openapi/src/auth.rs`.
type AuthOp = (&'static str, &'static str, Verb, &'static str);

/// The `/docs/auth/{slug}` pages: (slug, page label, lede, operations).
/// Order is the sidebar/page/TOC order.
const AUTH_GROUPS: &[(&str, &str, &str, &[AuthOp])] = &[
    (
        "sessions",
        "Users & Sessions",
        "Register users and manage browser sessions. Requests are plain JSON; \
         responses are JSON:API documents, and the sign-up/sign-in/OAuth flows \
         also set a signed session cookie.",
        SESSION_OPS,
    ),
    (
        "api-keys",
        "API Keys",
        "Bearer credentials for API-first callers. Send a key (or session \
         token) as `Authorization: Bearer <token>`; plaintext keys are \
         returned exactly once when minted.",
        API_KEY_OPS,
    ),
    (
        "control-plane",
        "Control Plane",
        "Administering Charter itself: the registry surface and \
         the ledger. It takes the same session cookie or API key as the \
         endpoints above, but only from a user marked as an operator. That \
         mark is set with `charter admin`, or once at `/setup` when \
         `CHARTER_SETUP_TOKEN` is set and no operator exists yet. A user's \
         role has no bearing on it.",
        CONTROL_PLANE_OPS,
    ),
];

const CONTROL_PLANE_OPS: &[AuthOp] =
    &[("admin-whoami", "Who am I", Verb::Get, "/api/admin/whoami")];

const SESSION_OPS: &[AuthOp] = &[
    ("sign-up", "Sign up", Verb::Post, "/api/auth/sign-up/email"),
    ("sign-in", "Sign in", Verb::Post, "/api/auth/sign-in/email"),
    ("sign-out", "Sign out", Verb::Post, "/api/auth/sign-out"),
    (
        "get-session",
        "Get session",
        Verb::Get,
        "/api/auth/get-session",
    ),
    (
        "change-password",
        "Change password",
        Verb::Post,
        "/api/auth/change-password",
    ),
    (
        "oauth-authorize",
        "OAuth: authorize",
        Verb::Get,
        "/api/auth/oauth/{provider}/authorize",
    ),
    (
        "oauth-callback",
        "OAuth: callback",
        Verb::Get,
        "/api/auth/oauth/{provider}/callback",
    ),
];

const API_KEY_OPS: &[AuthOp] = &[
    (
        "api-key-create",
        "Create API key",
        Verb::Post,
        "/api/auth/api-key",
    ),
    (
        "api-key-list",
        "List API keys",
        Verb::Get,
        "/api/auth/api-key",
    ),
    (
        "api-key-revoke",
        "Revoke API key",
        Verb::Delete,
        "/api/auth/api-key/{id}",
    ),
    (
        "token",
        "Exchange credentials",
        Verb::Post,
        "/api/auth/token",
    ),
    ("whoami", "Who am I", Verb::Get, "/api/auth/whoami"),
];

/// The `/docs/registry/{slug}` pages: (slug, page label, lede, operations).
/// These are the admin-only `/registry/*` registry endpoints, present only
/// when the spec is loaded with `include_registry` (see `crate::load`).
const REGISTRY_GROUPS: &[(&str, &str, &str, &[AuthOp])] = &[
    (
        "resources",
        "Resources",
        "Define the collections the API exposes. Each row becomes a `/v1/{name}` \
         resource. Requests are plain JSON; responses are JSON:API documents.",
        RESOURCE_REGISTRY_OPS,
    ),
    (
        "fields",
        "Fields",
        "Declare reusable field definitions: name, type, and display metadata. \
         A definition is not on a resource until you attach it under Field bindings.",
        FIELD_REGISTRY_OPS,
    ),
    (
        "resource-fields",
        "Field bindings",
        "Attach a field definition to one resource and set the rules that apply \
         only there: `required`, `sortable`, `searchable`, and `unique`. Create \
         the definition first under Fields. `{resource}` and `{field}` each \
         accept a UUID or a name.",
        RESOURCE_FIELD_REGISTRY_OPS,
    ),
    (
        "permissions",
        "Permissions",
        "Grant a role an action (`create`/`read`/`update`/`delete`) on a \
         resource, scoped to a set of fields and optional row filters.",
        PERMISSION_REGISTRY_OPS,
    ),
    (
        "webhooks",
        "Webhooks",
        "Register outbound webhook subscriptions. Matching record mutations \
         enqueue signed HTTP deliveries with retry according to each row's \
         retry_config.",
        WEBHOOK_REGISTRY_OPS,
    ),
    (
        "ledger",
        "Ledger",
        "Read the append-only audit log. Schema changes, auth events, and \
         imports append rows. There is no HTTP route that creates or edits them.",
        LEDGER_REGISTRY_OPS,
    ),
];

/// The five CRUD operations for one registry entity. `{e}` collection / item
/// paths are spelled out per entity so they match the spec keys verbatim.
macro_rules! registry_ops {
    ($name:ident, $collection:literal, $item:literal) => {
        const $name: &[AuthOp] = &[
            ("list", "List", Verb::Get, $collection),
            ("create", "Create", Verb::Post, $collection),
            ("fetch", "Fetch", Verb::Get, $item),
            ("update", "Update", Verb::Patch, $item),
            ("delete", "Delete", Verb::Delete, $item),
        ];
    };
}

registry_ops!(
    RESOURCE_REGISTRY_OPS,
    "/registry/resources",
    "/registry/resources/{id}"
);
registry_ops!(
    FIELD_REGISTRY_OPS,
    "/registry/fields",
    "/registry/fields/{id}"
);
registry_ops!(
    PERMISSION_REGISTRY_OPS,
    "/registry/permissions",
    "/registry/permissions/{id}"
);
registry_ops!(
    WEBHOOK_REGISTRY_OPS,
    "/registry/webhooks",
    "/registry/webhooks/{id}"
);

/// Attach, update, and detach a field on one resource. Not the flat
/// `/registry/fields` definition CRUD.
const RESOURCE_FIELD_REGISTRY_OPS: &[AuthOp] = &[
    (
        "list",
        "List",
        Verb::Get,
        "/registry/resources/{resource}/fields",
    ),
    (
        "attach",
        "Attach",
        Verb::Post,
        "/registry/resources/{resource}/fields",
    ),
    (
        "fetch",
        "Fetch",
        Verb::Get,
        "/registry/resources/{resource}/fields/{field}",
    ),
    (
        "update",
        "Update",
        Verb::Patch,
        "/registry/resources/{resource}/fields/{field}",
    ),
    (
        "detach",
        "Detach",
        Verb::Delete,
        "/registry/resources/{resource}/fields/{field}",
    ),
];

const LEDGER_REGISTRY_OPS: &[AuthOp] = &[
    ("list", "List", Verb::Get, "/registry/ledger"),
    ("fetch", "Fetch", Verb::Get, "/registry/ledger/{id}"),
];

/// The `/docs/mcp` page. Resource MCP is the end-user mount; Admin MCP is
/// the operator mount.
const MCP_OPS: &[AuthOp] = &[
    ("resource", "Resource MCP", Verb::Post, "/v1/mcp"),
    ("admin", "Admin MCP", Verb::Post, "/mcp"),
];

/// The set of documented resource names, derived from the spec's path keys
/// (first segment after `/v1/`, excluding `/registry/*`).
pub(crate) fn resource_names(spec: &Value) -> Vec<String> {
    let mut names = BTreeSet::new();
    if let Some(paths) = spec.get("paths").and_then(Value::as_object) {
        for key in paths.keys() {
            if let Some(rest) = key.strip_prefix("/v1/") {
                let segment = rest.split('/').next().unwrap_or_default();
                // `/v1/mcp` is Resource MCP, a static mount. The router gives
                // it priority over `/{resource}`, so a collection of that name
                // is not a documented resource.
                if !segment.is_empty() && segment != "registry" && segment != "mcp" {
                    names.insert(segment.to_owned());
                }
            }
        }
    }
    names.into_iter().collect()
}

/// The spec's `info.description`, for the landing page (may be empty).
pub(crate) fn spec_description(spec: &Value) -> String {
    spec.get("info")
        .and_then(|info| info.get("description"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Left-nav / landing-grid entries for every documented resource.
pub(crate) fn nav(spec: &Value) -> Vec<NavItem> {
    resource_names(spec)
        .into_iter()
        .map(|name| NavItem {
            label: humanize(&name),
            href: format!("/docs/{name}"),
            name,
            active: false,
        })
        .collect()
}

/// Build the full page model for one resource, or `None` if it isn't in the
/// spec.
pub(crate) fn resource_doc(
    spec: &Value,
    resources: &[ResourceRow],
    fields: &[ResourceField],
    name: &str,
) -> Option<ResourceDoc> {
    let coll_key = format!("/v1/{name}");
    let paths = spec.get("paths")?;
    paths.get(&coll_key)?;

    let resource = resources.iter().find(|r| r.name == name);
    let description = resource.and_then(|r| r.description.clone());
    let field_order: Vec<&ResourceField> = resource.map_or_else(Vec::new, |r| {
        fields.iter().filter(|f| f.resource_id == r.id).collect()
    });

    let response_props = attributes_props(paths, &coll_key, "get", "responses", "200");
    let request_props = attributes_props(paths, &coll_key, "post", "requestBody", "");
    let required = required_set(paths, &coll_key);

    let (properties, system_properties) =
        build_properties(&response_props, &field_order, &required);
    let (filter_groups, structural_params) = build_filters(paths.get(&coll_key), &field_order);
    let anonymous_ok = resource.is_some_and(|row| row.allow_anonymous_access);
    let operations = build_operations(
        spec,
        paths,
        name,
        &request_props,
        &response_props,
        anonymous_ok,
    );

    Some(ResourceDoc {
        label: humanize(name),
        name: name.to_owned(),
        description,
        properties,
        system_properties,
        filter_groups,
        structural_params,
        operations,
    })
}

/// The "On this page" anchors for a resource page.
pub(crate) fn resource_toc(doc: &ResourceDoc) -> Vec<TocItem> {
    let mut toc = Vec::new();
    if !doc.properties.is_empty() || !doc.system_properties.is_empty() {
        toc.push(toc_item("properties", "Properties"));
    }
    if !doc.filter_groups.is_empty() {
        toc.push(toc_item("filters", "Filters"));
    }
    for op in &doc.operations {
        toc.push(TocItem {
            anchor: format!("op-{}", op.id),
            label: op.label.clone(),
            level: 1,
        });
    }
    toc
}

fn toc_item(anchor: &str, label: &str) -> TocItem {
    TocItem {
        anchor: anchor.to_owned(),
        label: label.to_owned(),
        level: 1,
    }
}

fn build_properties(
    response_props: &Map<String, Value>,
    field_order: &[&ResourceField],
    required: &BTreeSet<String>,
) -> (Vec<PropertyDoc>, Vec<PropertyDoc>) {
    let mut properties = Vec::new();
    let mut system = Vec::new();
    let mut seen = BTreeSet::new();

    // Declared fields first, in DB order.
    for field in field_order {
        if let Some(schema) = response_props.get(&field.name) {
            let label = field
                .display_name
                .clone()
                .unwrap_or_else(|| humanize(&field.name));
            properties.push(property_doc(
                &field.name,
                schema,
                label,
                required.contains(&field.name),
                Some(field),
            ));
            seen.insert(field.name.clone());
        }
    }

    // Anything else the spec exposes: timestamps go to the system table,
    // the rest (shouldn't normally happen) appended alphabetically.
    for (name, schema) in response_props {
        if seen.contains(name) {
            continue;
        }
        if name == "created_at" || name == "updated_at" {
            system.push(property_doc(name, schema, humanize(name), false, None));
        } else {
            properties.push(property_doc(
                name,
                schema,
                humanize(name),
                required.contains(name),
                None,
            ));
        }
    }

    (properties, system)
}

fn property_doc(
    name: &str,
    schema: &Value,
    label: String,
    required: bool,
    field: Option<&ResourceField>,
) -> PropertyDoc {
    let mut type_label = type_label(schema);
    let mut constraints = constraints(schema);
    if let Some(rel) = field.and_then(ResourceField::relation) {
        "relation".clone_into(&mut type_label);
        let cardinality = rel.cardinality.as_str();
        constraints.push(format!("\u{2192} {} ({cardinality})", rel.resource));
        let include_as = rel.name.as_deref().unwrap_or(name);
        constraints.push(format!("include as {include_as}"));
    } else if schema.get("x-charter-relation").is_some() {
        "relation".clone_into(&mut type_label);
    }
    PropertyDoc {
        name: name.to_owned(),
        label,
        type_label,
        required,
        default: schema
            .get("default")
            .filter(|v| !v.is_null())
            .map(render_value),
        constraints,
        enum_values: enum_values(schema),
        description: schema
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

fn type_label(schema: &Value) -> String {
    if schema.get("x-charter-relation").is_some() {
        return "relation".to_owned();
    }
    if schema.get("enum").is_some() {
        return "enum".to_owned();
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => schema
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("string")
            .to_owned(),
        Some(other) => other.to_owned(),
        None => "json".to_owned(),
    }
}

fn constraints(schema: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(v) = schema.get("maxLength") {
        out.push(format!("max length {v}"));
    }
    if let Some(v) = schema.get("minLength") {
        out.push(format!("min length {v}"));
    }
    if let Some(v) = schema.get("minimum") {
        out.push(format!("\u{2265} {v}"));
    }
    if let Some(v) = schema.get("maximum") {
        out.push(format!("\u{2264} {v}"));
    }
    out
}

fn enum_values(schema: &Value) -> Vec<String> {
    schema
        .get("enum")
        .and_then(Value::as_array)
        .map(|values| values.iter().map(render_value).collect())
        .unwrap_or_default()
}

fn build_filters(
    coll: Option<&Value>,
    field_order: &[&ResourceField],
) -> (Vec<FilterGroup>, Vec<StructuralParam>) {
    let params = coll
        .and_then(|c| c.get("get"))
        .and_then(|g| g.get("parameters"))
        .and_then(Value::as_array);
    let Some(params) = params else {
        return (Vec::new(), Vec::new());
    };

    let mut groups: BTreeMap<String, Vec<FilterParam>> = BTreeMap::new();
    let mut structural: BTreeMap<String, String> = BTreeMap::new();

    for param in params {
        let Some(name) = param.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some((field, op)) = name.split_once("__") {
            let kind = param.get("schema").map_or_else(
                || value_kind(op, &Value::Null),
                |schema| value_kind(op, schema),
            );
            groups
                .entry(field.to_owned())
                .or_default()
                .push(FilterParam {
                    name: name.to_owned(),
                    op: op.to_owned(),
                    value_kind: kind,
                    description: param_description(param),
                });
        } else {
            structural.insert(name.to_owned(), structural_description(name, param));
        }
    }

    for params in groups.values_mut() {
        params.sort_by_key(|p| op_rank(&p.op));
    }

    // Emit groups in field-declaration order, then any leftovers alphabetically.
    let mut filter_groups = Vec::new();
    for field in field_order {
        if let Some(params) = groups.remove(&field.name) {
            filter_groups.push(FilterGroup {
                field: field.name.clone(),
                params,
            });
        }
    }
    for (field, params) in groups {
        filter_groups.push(FilterGroup { field, params });
    }

    let structural_params = STRUCTURAL
        .iter()
        .filter_map(|name| {
            structural.get(*name).map(|description| StructuralParam {
                name: (*name).to_owned(),
                description: description.clone(),
            })
        })
        .collect();

    (filter_groups, structural_params)
}

fn value_kind(op: &str, schema: &Value) -> String {
    match op {
        "is_null" | "is_not_null" => "boolean".to_owned(),
        "in" | "nin" => "JSON array".to_owned(),
        _ => type_label(schema),
    }
}

fn op_rank(op: &str) -> usize {
    OP_ORDER
        .iter()
        .position(|o| *o == op)
        .unwrap_or(OP_ORDER.len())
}

fn param_description(param: &Value) -> String {
    param
        .get("description")
        .and_then(Value::as_str)
        .or_else(|| {
            param
                .get("schema")
                .and_then(|s| s.get("description"))
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_owned()
}

fn structural_description(name: &str, param: &Value) -> String {
    let described = param_description(param);
    if !described.is_empty() {
        return described;
    }
    match name {
        "_limit" => "Maximum number of rows to return (default 100, max 1000).",
        "_offset" => "Number of rows to skip before collecting results (default 0).",
        "_sort" => "Field to sort by; prefix with `-` for descending.",
        "fields" => "Comma-separated list of fields to include in the response.",
        "include" => "Comma-separated relation paths to sideload.",
        _ => "",
    }
    .to_owned()
}

fn build_operations(
    spec: &Value,
    paths: &Value,
    name: &str,
    request_props: &Map<String, Value>,
    response_props: &Map<String, Value>,
    anonymous_ok: bool,
) -> Vec<OperationDoc> {
    let mut out = Vec::new();
    for (id, label, method, suffix, verb) in OPERATIONS {
        let path = suffix.replace("{r}", name);
        let Some(op) = paths.get(&path).and_then(|p| p.get(verb)) else {
            continue;
        };
        let (request, responses) = examples_for(id, name, request_props, response_props);
        let form = crate::form::try_form(spec, method, &path, op, anonymous_ok);
        out.push(OperationDoc {
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            method: (*method).to_owned(),
            path,
            summary: op
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            description: op
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned),
            request,
            responses,
            errors: error_responses(op),
            form,
        });
    }
    out
}

fn examples_for(
    id: &str,
    name: &str,
    request_props: &Map<String, Value>,
    response_props: &Map<String, Value>,
) -> (Option<ExampleDoc>, Vec<ExampleDoc>) {
    let jsonapi = |label: &str, body: &Value| ExampleDoc {
        label: label.to_owned(),
        media_type: JSONAPI.to_owned(),
        body: example::pretty(body),
    };
    match id {
        "list" => (
            None,
            vec![jsonapi(
                "200 OK",
                &example::collection_envelope(name, response_props),
            )],
        ),
        "create" => (
            Some(jsonapi(
                "Request",
                &example::request_envelope(name, request_props),
            )),
            vec![jsonapi(
                "201 Created",
                &example::write_envelope(name, response_props),
            )],
        ),
        "show" => (
            None,
            vec![jsonapi(
                "200 OK",
                &example::single_envelope(name, response_props),
            )],
        ),
        "replace" => (
            Some(jsonapi(
                "Request",
                &example::request_envelope(name, request_props),
            )),
            vec![jsonapi(
                "200 OK",
                &example::write_envelope(name, response_props),
            )],
        ),
        "update" => (
            Some(jsonapi(
                "Request (partial)",
                &example::request_envelope(name, &subset(request_props, 2)),
            )),
            vec![jsonapi(
                "200 OK",
                &example::write_envelope(name, response_props),
            )],
        ),
        "import" => (
            Some(ExampleDoc {
                label: "Request (CSV)".to_owned(),
                media_type: "text/csv".to_owned(),
                body: example::csv_example(request_props),
            }),
            vec![
                jsonapi(
                    "200 Preview (action=preview)",
                    &example::import_preview_envelope(name, request_props),
                ),
                jsonapi(
                    "202 Accepted (action=import)",
                    &example::import_accepted_envelope(),
                ),
            ],
        ),
        // delete (204) and any unknown: no bodies.
        _ => (None, Vec::new()),
    }
}

fn error_responses(op: &Value) -> Vec<ErrorResponse> {
    let mut out = Vec::new();
    if let Some(responses) = op.get("responses").and_then(Value::as_object) {
        // `responses` is a BTreeMap, so keys arrive in ascending status order.
        for (status, body) in responses {
            if status.starts_with('2') {
                continue;
            }
            out.push(ErrorResponse {
                status: status.clone(),
                description: body
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
    out
}

/// Static sidebar entries for the Authentication section. `name` carries a
/// `/` (`auth/{slug}`) so it can never collide with a resource name.
pub(crate) fn auth_nav() -> Vec<NavItem> {
    AUTH_GROUPS
        .iter()
        .map(|(slug, label, ..)| NavItem {
            name: format!("auth/{slug}"),
            label: (*label).to_owned(),
            href: format!("/docs/auth/{slug}"),
            active: false,
        })
        .collect()
}

/// Build the page model for `/docs/auth/{slug}`, or `None` when the slug is
/// unknown.
pub(crate) fn auth_page(spec: &Value, slug: &str) -> Option<AuthPageDoc> {
    let (_, label, intro, ops) = AUTH_GROUPS.iter().find(|(s, ..)| *s == slug)?;
    Some(AuthPageDoc {
        label: (*label).to_owned(),
        intro: (*intro).to_owned(),
        operations: ops
            .iter()
            .filter_map(|op| auth_operation(spec, op))
            .collect(),
    })
}

/// The "On this page" anchors for an auth page.
pub(crate) fn auth_toc(page: &AuthPageDoc) -> Vec<TocItem> {
    page.operations
        .iter()
        .map(|op| TocItem {
            anchor: format!("op-{}", op.id),
            label: op.label.clone(),
            level: 1,
        })
        .collect()
}

/// Build one auth `OperationDoc` from the spec. Examples are embedded in the
/// spec rather than synthesized; the errors table keeps only 4xx/5xx so
/// OAuth `302`s stay out of it.
fn auth_operation(spec: &Value, (id, label, verb, path): &AuthOp) -> Option<OperationDoc> {
    let op = spec.get("paths")?.get(*path)?.get(verb.key())?;
    let form = crate::form::try_form(spec, verb.upper(), path, op, false);
    Some(OperationDoc {
        id: (*id).to_owned(),
        label: (*label).to_owned(),
        method: verb.upper().to_owned(),
        path: (*path).to_owned(),
        summary: op
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        description: op
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
        request: embedded_request_example(op),
        responses: embedded_response_examples(op),
        errors: client_server_errors(op),
        form,
    })
}

/// The request body's embedded example, when the operation takes a body.
fn embedded_request_example(op: &Value) -> Option<ExampleDoc> {
    let content = op.get("requestBody")?.get("content")?.as_object()?;
    let (media_type, body) = content.iter().next()?;
    Some(ExampleDoc {
        label: "Request".to_owned(),
        media_type: media_type.clone(),
        body: example::pretty(body.get("example")?),
    })
}

/// Embedded examples for every 2xx response, in ascending status order.
fn embedded_response_examples(op: &Value) -> Vec<ExampleDoc> {
    let Some(responses) = op.get("responses").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (status, body) in responses {
        if !status.starts_with('2') {
            continue;
        }
        let Some(content) = body.get("content").and_then(Value::as_object) else {
            continue;
        };
        for (media_type, media) in content {
            if let Some(example) = media.get("example") {
                out.push(ExampleDoc {
                    label: status_label(status),
                    media_type: media_type.clone(),
                    body: example::pretty(example),
                });
            }
        }
    }
    out
}

/// Documented 4xx/5xx responses. Stricter than [`error_responses`] (which
/// keeps all non-2xx), so OAuth redirects don't land under "Errors".
fn client_server_errors(op: &Value) -> Vec<ErrorResponse> {
    error_responses(op)
        .into_iter()
        .filter(|e| e.status.starts_with('4') || e.status.starts_with('5'))
        .collect()
}

/// `"200"` → `"200 OK"` for the well-known success statuses.
fn status_label(status: &str) -> String {
    match status {
        "200" => "200 OK".to_owned(),
        "201" => "201 Created".to_owned(),
        "202" => "202 Accepted".to_owned(),
        "204" => "204 No Content".to_owned(),
        other => other.to_owned(),
    }
}

// The admin `/registry/*` registry endpoints are structurally identical to
// the auth surface, so these reuse `AuthPageDoc` and `auth_operation`.

/// Static sidebar entries for the Registry section. `name` carries a `/`
/// (`registry/{slug}`) so it can never collide with a resource name.
pub(crate) fn registry_nav() -> Vec<NavItem> {
    REGISTRY_GROUPS
        .iter()
        .map(|(slug, label, ..)| NavItem {
            name: format!("registry/{slug}"),
            label: (*label).to_owned(),
            href: format!("/docs/registry/{slug}"),
            active: false,
        })
        .collect()
}

/// Build the page model for `/docs/registry/{slug}`, or `None` when the slug is
/// unknown or the spec wasn't loaded with the registry routes.
pub(crate) fn registry_page(spec: &Value, slug: &str) -> Option<AuthPageDoc> {
    let (_, label, intro, ops) = REGISTRY_GROUPS.iter().find(|(s, ..)| *s == slug)?;
    let operations: Vec<OperationDoc> = ops
        .iter()
        .filter_map(|op| auth_operation(spec, op))
        .collect();
    // Opt-in: an empty result means the spec wasn't built with `include_registry`.
    if operations.is_empty() {
        return None;
    }
    Some(AuthPageDoc {
        label: (*label).to_owned(),
        intro: (*intro).to_owned(),
        operations,
    })
}

/// The "On this page" anchors for a registry page (same shape as auth).
pub(crate) fn registry_toc(page: &AuthPageDoc) -> Vec<TocItem> {
    auth_toc(page)
}

/// Sidebar entry for the MCP page. `name` is `mcp`, matching `/docs/mcp`.
pub(crate) fn mcp_nav() -> Vec<NavItem> {
    vec![NavItem {
        name: "mcp".to_owned(),
        label: "MCP".to_owned(),
        href: "/docs/mcp".to_owned(),
        active: false,
    }]
}

/// Build the page model for `/docs/mcp`.
pub(crate) fn mcp_page(spec: &Value) -> Option<AuthPageDoc> {
    let operations: Vec<OperationDoc> = MCP_OPS
        .iter()
        .filter_map(|op| auth_operation(spec, op))
        .collect();
    if operations.is_empty() {
        return None;
    }
    Some(AuthPageDoc {
        label: "MCP".to_owned(),
        intro: "Two Streamable HTTP endpoints. Resource MCP at `/v1/mcp` runs \
                 record tools as the user behind a `crt_…` key or access token. \
                 Admin MCP at `/mcp` requires an operator and can change the schema."
            .to_owned(),
        operations,
    })
}

/// The "On this page" anchors for the MCP page.
pub(crate) fn mcp_toc(page: &AuthPageDoc) -> Vec<TocItem> {
    auth_toc(page)
}

/// Drill to an operation's attributes `properties` map. `container` is
/// `"responses"` (then `status`) or `"requestBody"` (then `status` is unused).
fn attributes_props(
    paths: &Value,
    path_key: &str,
    verb: &str,
    container: &str,
    status: &str,
) -> Map<String, Value> {
    let schema = paths
        .get(path_key)
        .and_then(|p| p.get(verb))
        .and_then(|op| {
            let content = if container == "responses" {
                op.get("responses").and_then(|r| r.get(status))
            } else {
                op.get("requestBody")
            };
            content
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get(JSONAPI))
                .and_then(|m| m.get("schema"))
        });
    let Some(schema) = schema else {
        return Map::new();
    };

    // Collection responses wrap the object in `data.items`; single responses
    // and create requests use `data` directly.
    let data = schema.get("properties").and_then(|p| p.get("data"));
    let Some(resource_object) = data.and_then(|d| d.get("items")).or(data) else {
        return Map::new();
    };

    resource_object
        .get("properties")
        .and_then(|p| p.get("attributes"))
        .and_then(|a| a.get("properties"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn required_set(paths: &Value, coll_key: &str) -> BTreeSet<String> {
    paths
        .get(coll_key)
        .and_then(|p| p.get("post"))
        .and_then(|op| op.get("requestBody"))
        .and_then(|b| b.get("content"))
        .and_then(|c| c.get(JSONAPI))
        .and_then(|m| m.get("schema"))
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.get("data"))
        .and_then(|d| d.get("properties"))
        .and_then(|p| p.get("attributes"))
        .and_then(|a| a.get("required"))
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

fn subset(props: &Map<String, Value>, n: usize) -> Map<String, Value> {
    props
        .iter()
        .take(n)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn render_value(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            value.to_string()
        }
    }
}

/// The landing page's "On this page" anchors.
pub(crate) fn landing_toc() -> Vec<TocItem> {
    [
        ("introduction", "Introduction"),
        ("base-url", "Base URL"),
        ("authentication", "Authentication"),
        ("pagination", "Pagination"),
        ("filtering", "Filtering & sorting"),
        ("resources", "Resources"),
        ("administration", "Administration"),
    ]
    .into_iter()
    .map(|(anchor, label)| TocItem {
        anchor: anchor.to_owned(),
        label: label.to_owned(),
        level: 1,
    })
    .collect()
}

/// Turn a snake/kebab field name into a Title-Cased label.
pub(crate) fn humanize(name: &str) -> String {
    name.split(['_', '-'])
        .filter(|s| !s.is_empty())
        .map(capitalize)
        .collect::<Vec<_>>()
        .join(" ")
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use kernel::db::{PermissionRow, ResourceRow};
    use serde_json::{Value, json};
    use uuid::Uuid;

    fn resource(id: Uuid, name: &str, read_only: bool) -> ResourceRow {
        ResourceRow {
            id,
            name: name.to_owned(),
            description: Some(format!("The {name} resource.")),
            enabled: true,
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
            sortable: true,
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

    fn permission(resource_id: Uuid, action: &str) -> PermissionRow {
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id,
            role: "agent".to_owned(),
            action: action.to_owned(),
            fields: json!([]),
            filters: None,
            checks: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn fixture() -> (Value, Vec<ResourceRow>, Vec<ResourceField>) {
        let id = Uuid::new_v4();
        let r = resource(id, "things", false);
        let mut title = field(id, "title", "string");
        title.required = true;
        title.searchable = true;
        title.display_name = Some("Title".to_owned());
        let count = field(id, "count", "number");
        let resources = vec![r];
        let fields = vec![title, count];
        let perms = vec![
            permission(id, "create"),
            permission(id, "update"),
            permission(id, "delete"),
            permission(id, "import"),
        ];
        let spec = openapi::build_spec(&resources, &fields, &perms, false);
        (spec, resources, fields)
    }

    #[test]
    fn resource_names_from_paths() {
        let (spec, ..) = fixture();
        assert_eq!(resource_names(&spec), vec!["things".to_owned()]);
    }

    #[test]
    fn operations_match_spec_verbs() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let ids: Vec<&str> = doc.operations.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "list", "create", "show", "replace", "update", "delete", "import"
            ]
        );
    }

    #[test]
    fn read_only_resource_has_only_reads() {
        let id = Uuid::new_v4();
        let r = resource(id, "things", true);
        let f = field(id, "title", "string");
        let perms = vec![permission(id, "read")];
        let spec = openapi::build_spec(
            std::slice::from_ref(&r),
            std::slice::from_ref(&f),
            &perms,
            false,
        );
        let doc = resource_doc(&spec, &[r], &[f], "things").unwrap();
        let ids: Vec<&str> = doc.operations.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec!["list", "show"]);
    }

    #[test]
    fn properties_use_declared_order_and_display_name() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let names: Vec<&str> = doc.properties.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["title", "count"],
            "declared (DB) order preserved"
        );
        let title = &doc.properties[0];
        assert_eq!(title.label, "Title");
        assert!(title.required);
        assert!(!doc.properties[1].required);
        let sys: Vec<&str> = doc
            .system_properties
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(sys, vec!["created_at", "updated_at"]);
    }

    #[test]
    fn relation_property_documents_target_and_include_path() {
        let id = Uuid::new_v4();
        let r = resource(id, "states", false);
        let mut name = field(id, "name", "string");
        name.required = true;
        let mut county_id = field(id, "county_id", "relation");
        county_id.required = true;
        county_id.relations = Some(json!({
            "resource": "counties",
            "field": "id",
            "type": "many-to-one",
            "name": "county",
        }));
        let resources = vec![r];
        let fields = vec![name, county_id];
        let perms = vec![
            permission(id, "create"),
            permission(id, "update"),
            permission(id, "delete"),
            permission(id, "import"),
            permission(id, "read"),
        ];
        let spec = openapi::build_spec(&resources, &fields, &perms, false);
        let doc = resource_doc(&spec, &resources, &fields, "states").unwrap();
        let prop = doc
            .properties
            .iter()
            .find(|p| p.name == "county_id")
            .expect("county_id property");
        assert_eq!(prop.type_label, "relation");
        assert!(
            prop.constraints
                .iter()
                .any(|c| c.contains("counties") && c.contains("many-to-one")),
            "constraints should name the target: {:?}",
            prop.constraints
        );
        assert!(
            prop.constraints.iter().any(|c| c == "include as county"),
            "constraints should name the include alias: {:?}",
            prop.constraints
        );
        assert!(
            prop.description
                .as_deref()
                .is_some_and(|d| d.contains("counties") && d.contains("?include=county")),
            "description should explain sideload: {:?}",
            prop.description
        );
    }

    #[test]
    fn create_example_returns_relation_ids_without_a_relationships_member() {
        let id = Uuid::new_v4();
        let r = resource(id, "posts", false);
        let mut title = field(id, "title", "string");
        title.required = true;
        let mut author_id = field(id, "author_id", "relation");
        author_id.relations = Some(json!({
            "resource": "users",
            "field": "id",
            "type": "many-to-one",
            "name": "author",
        }));
        let mut comment_ids = field(id, "comment_ids", "relation");
        comment_ids.relations = Some(json!({
            "resource": "comments",
            "field": "id",
            "type": "one-to-many",
            "name": "comments",
        }));
        let resources = vec![r];
        let fields = vec![title, author_id, comment_ids];
        let perms = vec![permission(id, "create"), permission(id, "read")];
        let spec = openapi::build_spec(&resources, &fields, &perms, false);
        let doc = resource_doc(&spec, &resources, &fields, "posts").unwrap();

        let created = doc
            .operations
            .iter()
            .find(|o| o.id == "create")
            .unwrap()
            .responses
            .iter()
            .find(|response| response.label == "201 Created")
            .unwrap();
        let created_body: Value =
            serde_json::from_str(&created.body).expect("create example is json");
        assert_eq!(
            created_body["data"]["attributes"]["author_id"],
            json!("9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d")
        );
        assert_eq!(
            created_body["data"]["attributes"]["comment_ids"],
            json!(["9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d"])
        );
        assert!(created_body["data"].get("relationships").is_none());
        assert!(created_body.get("included").is_none());

        let shown = doc
            .operations
            .iter()
            .find(|o| o.id == "show")
            .unwrap()
            .responses
            .iter()
            .find(|response| response.label == "200 OK")
            .unwrap();
        let shown_body: Value = serde_json::from_str(&shown.body).expect("show example is json");
        assert_eq!(
            shown_body["data"]["relationships"]["author"]["data"]["type"],
            json!("users")
        );
        assert_eq!(
            shown_body["data"]["relationships"]["comments"]["data"],
            json!([{
                "type": "comments",
                "id": "9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d"
            }])
        );
    }

    #[test]
    fn searchable_string_has_text_operators() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let title_group = doc
            .filter_groups
            .iter()
            .find(|g| g.field == "title")
            .unwrap();
        let ops: Vec<&str> = title_group.params.iter().map(|p| p.op.as_str()).collect();
        assert!(ops.contains(&"ilike"), "searchable string exposes ilike");
        assert!(ops.contains(&"eq"));
    }

    #[test]
    fn structural_params_present_and_ordered() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let names: Vec<&str> = doc
            .structural_params
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names.first(), Some(&"_limit"));
        assert!(names.contains(&"_sort"));
    }

    #[test]
    fn create_example_has_request_and_response() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let create = doc.operations.iter().find(|o| o.id == "create").unwrap();
        let req = create.request.as_ref().unwrap();
        assert!(req.body.contains("\"type\": \"things\""));
        assert!(req.body.contains("\"title\""));
        assert_ne!(create.responses.len(), 0);
    }

    #[test]
    fn import_operation_documents_request_and_responses() {
        let (spec, resources, fields) = fixture();
        let doc = resource_doc(&spec, &resources, &fields, "things").unwrap();
        let import = doc.operations.iter().find(|o| o.id == "import").unwrap();

        let req = import.request.as_ref().expect("import has a CSV request");
        assert_eq!(req.media_type, "text/csv");

        let labels: Vec<&str> = import.responses.iter().map(|r| r.label.as_str()).collect();
        assert!(
            labels.iter().any(|l| l.contains("200")),
            "import documents the preview response: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("202")),
            "import documents the accepted response: {labels:?}"
        );
        let preview = import
            .responses
            .iter()
            .find(|r| r.label.contains("200"))
            .unwrap();
        assert_eq!(preview.media_type, JSONAPI);
        assert!(
            preview.body.contains("csv_import_preview"),
            "preview body shows the report envelope: {}",
            preview.body
        );
        let accepted = import
            .responses
            .iter()
            .find(|r| r.label.contains("202"))
            .unwrap();
        assert!(
            accepted.body.contains("batch_id"),
            "accepted body shows the batch descriptor: {}",
            accepted.body
        );
    }

    #[test]
    fn unknown_resource_is_none() {
        let (spec, resources, fields) = fixture();
        assert!(resource_doc(&spec, &resources, &fields, "nope").is_none());
    }

    #[test]
    fn auth_pages_built_for_both_groups() {
        let (spec, ..) = fixture();
        for (slug, _, _, ops) in AUTH_GROUPS {
            let page = auth_page(&spec, slug).unwrap();
            let ids: Vec<&str> = page.operations.iter().map(|o| o.id.as_str()).collect();
            let expected: Vec<&str> = ops.iter().map(|(id, ..)| *id).collect();
            assert_eq!(ids, expected, "every declared op renders, in order");
        }
        assert!(auth_page(&spec, "nope").is_none());
    }

    #[test]
    fn auth_examples_come_from_spec() {
        let (spec, ..) = fixture();
        let page = auth_page(&spec, "sessions").unwrap();

        let sign_up = page.operations.iter().find(|o| o.id == "sign-up").unwrap();
        let req = sign_up.request.as_ref().expect("sign-up has a request");
        assert_eq!(req.media_type, "application/json");
        assert!(req.body.contains("\"email\""));

        let sign_in = page.operations.iter().find(|o| o.id == "sign-in").unwrap();
        let ok = sign_in
            .responses
            .iter()
            .find(|r| r.label == "200 OK")
            .unwrap();
        assert_eq!(ok.media_type, JSONAPI);
        assert!(ok.body.contains("\"session\""));
        assert!(
            !ok.body.contains("\"token\""),
            "the session token is cookie-only and must not appear in the example: {}",
            ok.body
        );

        let keys = auth_page(&spec, "api-keys").unwrap();
        let create = keys
            .operations
            .iter()
            .find(|o| o.id == "api-key-create")
            .unwrap();
        let created = create
            .responses
            .iter()
            .find(|r| r.label == "201 Created")
            .unwrap();
        assert!(created.body.contains("\"key\""));
    }

    #[test]
    fn auth_errors_exclude_redirects() {
        let (spec, ..) = fixture();
        let page = auth_page(&spec, "sessions").unwrap();
        let authorize = page
            .operations
            .iter()
            .find(|o| o.id == "oauth-authorize")
            .unwrap();
        assert!(
            authorize.errors.iter().all(|e| !e.status.starts_with('3')),
            "the OAuth 302 must not appear under Errors"
        );
        assert_eq!(
            authorize.responses.len(),
            0,
            "a content-less 302 yields no example blocks"
        );
    }

    #[test]
    fn resource_names_ignore_auth_paths() {
        // /api/auth/* is always in the spec; resource nav must not pick it up.
        let (spec, ..) = fixture();
        assert_eq!(resource_names(&spec), vec!["things".to_owned()]);
        let empty = openapi::build_spec(&[], &[], &[], false);
        assert_eq!(resource_names(&empty), Vec::<String>::new());
    }

    #[test]
    fn resource_names_ignore_registry_paths() {
        let (_, resources, fields) = fixture();
        let spec = openapi::build_spec(&resources, &fields, &[], true);
        assert_eq!(resource_names(&spec), vec!["things".to_owned()]);
    }

    #[test]
    fn auth_nav_targets_auth_routes() {
        let hrefs: Vec<String> = auth_nav().into_iter().map(|i| i.href).collect();
        assert_eq!(
            hrefs,
            vec![
                "/docs/auth/sessions",
                "/docs/auth/api-keys",
                "/docs/auth/control-plane",
            ]
        );
        assert!(
            auth_nav().iter().all(|i| i.name.contains('/')),
            "auth nav names carry a `/` so they can't collide with resources"
        );
    }

    /// A spec built with the registry routes, for the registry-page tests.
    fn registry_spec() -> Value {
        openapi::build_spec(&[], &[], &[], true)
    }

    #[test]
    fn registry_pages_built_for_every_entity() {
        let spec = registry_spec();
        for (slug, _, _, ops) in REGISTRY_GROUPS {
            let page = registry_page(&spec, slug).unwrap();
            let ids: Vec<&str> = page.operations.iter().map(|o| o.id.as_str()).collect();
            let expected: Vec<&str> = ops.iter().map(|(id, ..)| *id).collect();
            assert_eq!(ids, expected, "every declared op renders, in order");
        }
        assert!(registry_page(&spec, "nope").is_none());
    }

    #[test]
    fn registry_pages_absent_without_registry() {
        // The default (public) spec omits the registry routes.
        let public = openapi::build_spec(&[], &[], &[], false);
        assert!(registry_page(&public, "resources").is_none());
    }

    #[test]
    fn registry_examples_come_from_spec() {
        let spec = registry_spec();
        let page = registry_page(&spec, "fields").unwrap();

        let create = page.operations.iter().find(|o| o.id == "create").unwrap();
        let req = create.request.as_ref().expect("create has a request");
        assert_eq!(req.media_type, "application/json");
        assert!(req.body.contains("\"name\""));
        // Fields are reusable definitions now, not bound to a single resource.
        assert!(!req.body.contains("\"resource_id\""));

        let created = create
            .responses
            .iter()
            .find(|r| r.label == "201 Created")
            .unwrap();
        assert_eq!(created.media_type, JSONAPI);
        assert!(created.body.contains("\"fields\""));

        // Delete is 204 — no body example, but a 404 in the errors table.
        let delete = page.operations.iter().find(|o| o.id == "delete").unwrap();
        assert_eq!(delete.responses.len(), 0, "204 yields no example block");
        assert!(delete.errors.iter().any(|e| e.status == "404"));
    }

    #[test]
    fn registry_nav_targets_registry_routes() {
        let items = registry_nav();
        let hrefs: Vec<String> = items.iter().map(|i| i.href.clone()).collect();
        assert_eq!(
            hrefs,
            vec![
                "/docs/registry/resources",
                "/docs/registry/fields",
                "/docs/registry/resource-fields",
                "/docs/registry/permissions",
                "/docs/registry/webhooks",
                "/docs/registry/ledger",
            ]
        );
        assert!(
            items.iter().all(|i| i.name.starts_with("registry/")),
            "registry nav names carry a `/` so they can't collide with resources"
        );
    }

    #[test]
    fn every_registry_operation_in_the_spec_has_a_docs_page() {
        let spec = registry_spec();
        let mut documented = BTreeSet::new();
        for (_, _, _, ops) in REGISTRY_GROUPS {
            for (_, _, verb, path) in *ops {
                documented.insert((verb.key(), *path));
            }
        }
        let paths = spec["paths"]
            .as_object()
            .expect("OpenAPI document has a paths object");
        for (path, item) in paths {
            if !path.starts_with("/registry/") {
                continue;
            }
            let Some(ops) = item.as_object() else {
                continue;
            };
            for verb in ops.keys() {
                if verb == "parameters" {
                    continue;
                }
                assert!(
                    documented.contains(&(verb.as_str(), path.as_str())),
                    "undocumented registry operation {verb} {path}"
                );
            }
        }
    }

    #[test]
    fn mcp_page_documents_resource_and_admin_mounts() {
        let spec = openapi::build_spec(&[], &[], &[], false);
        let page = mcp_page(&spec).expect("default spec documents both MCP mounts");
        let paths: Vec<&str> = page.operations.iter().map(|op| op.path.as_str()).collect();
        assert_eq!(paths, vec!["/v1/mcp", "/mcp"]);
        assert_eq!(resource_names(&spec), Vec::<String>::new());
    }

    #[test]
    fn humanize_titlecases() {
        assert_eq!(humanize("image_url"), "Image Url");
        assert_eq!(humanize("zip_code"), "Zip Code");
    }
}
