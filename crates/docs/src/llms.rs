//! LLM-oriented Markdown endpoints (`/llms.txt`, `/llms-full.txt`).
//!
//! Built from the same live registry / `OpenAPI` path as the HTML docs site.
//! See [`llms_disabled_from_env`].

use std::fmt::Write as _;
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use kernel::db::{Database, ResourceField, ResourceRow};
use serde_json::Value;

use crate::build;
use crate::error::DocsError;
use crate::load::{self, Loaded};
use crate::model::{AuthPageDoc, ExampleDoc, OperationDoc, ResourceDoc};

/// Shared state for the llms router.
#[derive(Clone)]
struct LlmsState {
    db: Arc<dyn Database>,
    display_name: String,
    version: &'static str,
    /// Public base URL (`CHARTER_BASE_URL`) for absolute links in `/llms.txt`.
    base_url: String,
}

/// Build the llms router. Owns `/llms.txt` and `/llms-full.txt` so the
/// composition root can `.merge` it alongside the API and docs routers.
///
/// `base_url` should be the deployment's public origin (no trailing slash
/// required); link lists in `/llms.txt` use absolute URLs per the llms.txt
/// convention.
pub fn llms_router(
    db: Arc<dyn Database>,
    display_name: String,
    version: &'static str,
    base_url: String,
) -> Router {
    Router::new()
        .route("/llms.txt", get(llms_txt))
        .route("/llms-full.txt", get(llms_full))
        .with_state(LlmsState {
            db,
            display_name,
            version,
            base_url,
        })
}

/// Whether `CHARTER_DISABLE_LLMS` asks for the llms endpoints to be left
/// unmounted. Accepts `1`, `true`, `on`, or `yes`.
#[must_use]
pub fn llms_disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_LLMS").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

async fn llms_txt(State(state): State<LlmsState>) -> Result<Response, DocsError> {
    let Loaded {
        spec,
        resources,
        fields,
    } = load::load(&state.db).await?;
    let body = render_llms_txt(
        &state.display_name,
        state.version,
        &state.base_url,
        &spec,
        &resources,
        &fields,
    );
    Ok(plain_text(body))
}

async fn llms_full(State(state): State<LlmsState>) -> Result<Response, DocsError> {
    let Loaded {
        spec,
        resources,
        fields,
    } = load::load(&state.db).await?;
    let body = render_llms_full(
        &state.display_name,
        state.version,
        &state.base_url,
        &spec,
        &resources,
        &fields,
    );
    Ok(plain_text(body))
}

fn plain_text(body: String) -> Response {
    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (
                header::CONTENT_DISPOSITION,
                header::HeaderValue::from_static("inline"),
            ),
        ],
        body,
    )
        .into_response()
}

/// Canonical `/llms.txt` index: H1, summary, prose, then H2 link lists.
#[must_use]
pub(crate) fn render_llms_txt(
    display_name: &str,
    version: &str,
    base_url: &str,
    spec: &Value,
    resources: &[ResourceRow],
    fields: &[ResourceField],
) -> String {
    let _ = fields;
    let base = trim_base(base_url);
    let description = build::spec_description(spec);
    let summary = if description.is_empty() {
        format!(
            "{display_name} is a JSON:API server. Send `Content-Type: {}` \
             and authenticate with `Authorization: Bearer <token>`.",
            openapi::JSONAPI_MEDIA_TYPE
        )
    } else {
        format!(
            "{description} Media type: `{}`. Authenticate with \
             `Authorization: Bearer <token>`.",
            openapi::JSONAPI_MEDIA_TYPE
        )
    };

    let mut out = String::new();
    let _ = writeln!(out, "# {display_name}");
    out.push('\n');
    let _ = writeln!(out, "> {summary}");
    out.push('\n');
    let _ = writeln!(
        out,
        "Base URL: `{base}`. Version {version}. The resource surface is \
         driven by the live registry — enable, disable, or reshape \
         collections without redeploying. Prefer `/llms-full.txt` for a \
         complete Markdown reference, or `/openapi.json` for machine-readable \
         schemas."
    );
    out.push('\n');

    let _ = writeln!(out, "## API reference");
    out.push('\n');
    push_link(
        &mut out,
        "Full API guide",
        &abs(base, "/llms-full.txt"),
        "Complete Markdown reference for auth, resources, and examples",
    );
    push_link(
        &mut out,
        "OpenAPI JSON",
        &abs(base, "/openapi.json"),
        "OpenAPI 3.1 document generated from the live registry",
    );
    push_link(
        &mut out,
        "OpenAPI YAML",
        &abs(base, "/openapi.yaml"),
        "Same spec as YAML",
    );
    push_link(
        &mut out,
        "HTML docs",
        &abs(base, "/docs"),
        "Human-readable documentation site",
    );
    out.push('\n');

    let nav = build::nav(spec);
    if !nav.is_empty() {
        let _ = writeln!(out, "## Resources");
        out.push('\n');
        for item in &nav {
            let desc = resources
                .iter()
                .find(|r| r.name == item.name)
                .and_then(|r| r.description.as_deref())
                .unwrap_or("JSON:API collection under `/v1`");
            push_link(
                &mut out,
                &item.label,
                &abs(base, &format!("/docs/{}", item.name)),
                desc,
            );
        }
        out.push('\n');
    }

    let _ = writeln!(out, "## Authentication");
    out.push('\n');
    for item in build::auth_nav() {
        push_link(&mut out, &item.label, &abs(base, &item.href), "");
    }
    out.push('\n');

    let _ = writeln!(out, "## Optional");
    out.push('\n');
    push_link(
        &mut out,
        "Resource MCP",
        &abs(base, "/docs/mcp"),
        "Streamable HTTP at POST /v1/mcp. Record tools, authenticated as the API user",
    );
    push_link(
        &mut out,
        "Admin MCP",
        &abs(base, "/mcp"),
        "Streamable HTTP MCP for operators (schema tools, admin-authenticated)",
    );
    for item in build::registry_nav() {
        push_link(
            &mut out,
            &format!("Registry: {}", item.label),
            &abs(base, &item.href),
            "Operator-only registry endpoints",
        );
    }

    out
}

/// Full Markdown API guide rendered from the docs view-models.
#[must_use]
pub(crate) fn render_llms_full(
    display_name: &str,
    version: &str,
    base_url: &str,
    spec: &Value,
    resources: &[ResourceRow],
    fields: &[ResourceField],
) -> String {
    let base = trim_base(base_url);
    let description = build::spec_description(spec);

    let mut out = String::new();
    let _ = writeln!(out, "# {display_name}");
    out.push('\n');
    if !description.is_empty() {
        let _ = writeln!(out, "{description}");
        out.push('\n');
    }
    let _ = writeln!(
        out,
        "Version {version}. Base URL: `{base}`. Every data-plane request \
         uses media type `{}`. Authenticate with \
         `Authorization: Bearer <token>` (API key or session token), or a \
         signed session cookie for browser flows.",
        openapi::JSONAPI_MEDIA_TYPE
    );
    out.push('\n');
    let _ = writeln!(
        out,
        "List endpoints accept `_limit`, `_offset`, `_sort`, `fields`, \
         `include`, and per-field filters named `{{field}}__{{op}}` (for \
         example `title__ilike`). Errors are JSON:API error documents. The \
         `/registry/*` metadata plane is operator-only and is summarized \
         under Optional in `/llms.txt` rather than expanded here."
    );
    out.push('\n');
    let _ = writeln!(
        out,
        "Also available: [OpenAPI JSON]({}), [HTML docs]({}).",
        abs(base, "/openapi.json"),
        abs(base, "/docs")
    );
    out.push('\n');

    let _ = writeln!(out, "## Authentication");
    out.push('\n');
    for item in build::auth_nav() {
        let Some(slug) = item.name.strip_prefix("auth/") else {
            continue;
        };
        let Some(page) = build::auth_page(spec, slug) else {
            continue;
        };
        write_auth_page(&mut out, &page);
    }

    let names = build::resource_names(spec);
    if !names.is_empty() {
        let _ = writeln!(out, "## Resources");
        out.push('\n');
        for name in &names {
            let Some(doc) = build::resource_doc(spec, resources, fields, name) else {
                continue;
            };
            write_resource(&mut out, &doc);
        }
    }

    out
}

fn write_auth_page(out: &mut String, page: &AuthPageDoc) {
    let _ = writeln!(out, "### {}", page.label);
    out.push('\n');
    let _ = writeln!(out, "{}", page.intro);
    out.push('\n');
    for op in &page.operations {
        write_operation(out, op);
    }
}

fn write_resource(out: &mut String, doc: &ResourceDoc) {
    let _ = writeln!(out, "### {}", doc.label);
    out.push('\n');
    let _ = writeln!(
        out,
        "Resource name: `{}`. Collection path: `/v1/{}`.",
        doc.name, doc.name
    );
    out.push('\n');
    if let Some(desc) = &doc.description {
        let _ = writeln!(out, "{desc}");
        out.push('\n');
    }

    if !doc.properties.is_empty() || !doc.system_properties.is_empty() {
        let _ = writeln!(out, "#### Properties");
        out.push('\n');
        for prop in doc.properties.iter().chain(doc.system_properties.iter()) {
            let mut line = format!("- `{}` ({}) — {}", prop.name, prop.type_label, prop.label);
            if prop.required {
                line.push_str("; required");
            }
            if let Some(default) = &prop.default {
                let _ = write!(line, "; default `{default}`");
            }
            for constraint in &prop.constraints {
                let _ = write!(line, "; {constraint}");
            }
            if !prop.enum_values.is_empty() {
                let _ = write!(line, "; enum: {}", prop.enum_values.join(", "));
            }
            if let Some(desc) = &prop.description {
                let _ = write!(line, ". {desc}");
            }
            let _ = writeln!(out, "{line}");
        }
        out.push('\n');
    }

    if !doc.filter_groups.is_empty() || !doc.structural_params.is_empty() {
        let _ = writeln!(out, "#### Query parameters");
        out.push('\n');
        for param in &doc.structural_params {
            let _ = writeln!(out, "- `{}`: {}", param.name, param.description);
        }
        for group in &doc.filter_groups {
            for param in &group.params {
                let _ = writeln!(
                    out,
                    "- `{}` ({}) — {}",
                    param.name, param.value_kind, param.description
                );
            }
        }
        out.push('\n');
    }

    let _ = writeln!(out, "#### Operations");
    out.push('\n');
    for op in &doc.operations {
        write_operation(out, op);
    }
}

fn write_operation(out: &mut String, op: &OperationDoc) {
    let _ = writeln!(out, "##### {} — `{} {}`", op.label, op.method, op.path);
    out.push('\n');
    let _ = writeln!(out, "{}", op.summary);
    out.push('\n');
    if let Some(desc) = &op.description {
        let _ = writeln!(out, "{desc}");
        out.push('\n');
    }
    if let Some(req) = &op.request {
        write_example(out, req);
    }
    for resp in &op.responses {
        write_example(out, resp);
    }
    if !op.errors.is_empty() {
        let _ = writeln!(out, "Errors:");
        out.push('\n');
        for err in &op.errors {
            let _ = writeln!(out, "- `{}`: {}", err.status, err.description);
        }
        out.push('\n');
    }
}

fn write_example(out: &mut String, example: &ExampleDoc) {
    let _ = writeln!(out, "{} (`{}`):", example.label, example.media_type);
    out.push('\n');
    let _ = writeln!(out, "```");
    out.push_str(&example.body);
    if !example.body.ends_with('\n') {
        out.push('\n');
    }
    let _ = writeln!(out, "```");
    out.push('\n');
}

fn push_link(out: &mut String, name: &str, url: &str, notes: &str) {
    if notes.is_empty() {
        let _ = writeln!(out, "- [{name}]({url})");
    } else {
        let _ = writeln!(out, "- [{name}]({url}): {notes}");
    }
}

fn trim_base(base_url: &str) -> &str {
    base_url.trim().trim_end_matches('/')
}

fn abs(base: &str, path: &str) -> String {
    format!("{base}{path}")
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use kernel::db::{PermissionRow, ResourceField, ResourceRow};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{render_llms_full, render_llms_txt};

    fn resource(id: Uuid, name: &str) -> ResourceRow {
        ResourceRow {
            id,
            name: name.to_owned(),
            description: Some(format!("{name} collection")),
            enabled: true,
            read_only: false,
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
        let r = resource(id, "things");
        let mut title = field(id, "title", "string");
        title.required = true;
        title.searchable = true;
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
    fn llms_txt_has_title_media_type_and_resource_links() {
        let (spec, resources, fields) = fixture();
        let body = render_llms_txt(
            "Demo API",
            "0.0.0-test",
            "https://api.example.com",
            &spec,
            &resources,
            &fields,
        );
        assert!(body.starts_with("# Demo API\n"));
        assert!(body.contains(openapi::JSONAPI_MEDIA_TYPE));
        assert!(body.contains("Authorization: Bearer"));
        assert!(body.contains("[Full API guide](https://api.example.com/llms-full.txt)"));
        assert!(body.contains("[OpenAPI JSON](https://api.example.com/openapi.json)"));
        assert!(body.contains("[Things](https://api.example.com/docs/things)"));
        assert!(body.contains("## Authentication"));
        assert!(body.contains("## Optional"));
        assert!(body.contains("[Resource MCP](https://api.example.com/docs/mcp)"));
        assert!(body.contains("POST /v1/mcp"));
        assert!(body.contains("[Admin MCP](https://api.example.com/mcp)"));
        assert!(
            body.contains("[Registry: Resources](https://api.example.com/docs/registry/resources)")
        );
    }

    #[test]
    fn llms_full_documents_resource_operations() {
        let (spec, resources, fields) = fixture();
        let body = render_llms_full(
            "Demo API",
            "0.0.0-test",
            "https://api.example.com/",
            &spec,
            &resources,
            &fields,
        );
        assert!(body.starts_with("# Demo API\n"));
        assert!(body.contains(openapi::JSONAPI_MEDIA_TYPE));
        assert!(body.contains("### Things"));
        assert!(body.contains("`things`"));
        assert!(body.contains("##### Create — `POST /v1/things`"));
        assert!(body.contains("#### Properties"));
        assert!(body.contains("`title`"));
    }

    #[test]
    fn trailing_slash_on_base_url_is_normalized() {
        let (spec, resources, fields) = fixture();
        let body = render_llms_txt(
            "Demo API",
            "1",
            "https://api.example.com/",
            &spec,
            &resources,
            &fields,
        );
        assert!(body.contains("https://api.example.com/llms-full.txt"));
        assert!(!body.contains("https://api.example.com//llms-full.txt"));
    }
}
