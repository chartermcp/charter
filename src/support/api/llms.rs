//! Markdown for `/llms.txt`, `/llms-full.txt`, and docs page twins.

use std::fmt::Write as _;

use crate::config::charter::{AuthMode, Charter};
use crate::support::api::docs::{
    self, ActionLink, ActionPage, DocsAction, DocsField, ErrorsPage, IndexPage, ResourcePage, SectionPage,
};
use crate::support::api::openapi;

const DESCRIBED_BY: &str = "</llms.txt>; rel=\"describedby\"; type=\"text/markdown\"";
const PAGE_PREAMBLE: &str = "> Fetch the documentation index at [/llms.txt](/llms.txt).\n\n";
const FMT_INFALLIBLE: &str = "BUG: fmt::Write for String is infallible";

/// Generated `/llms.txt` index, honoring title and summary overrides.
pub(crate) async fn index() -> laravel::Result<String> {
    let page = docs::index().await?;
    Ok(render_index(&page))
}

/// Generated `/llms-full.txt` guide in docs navigation order.
pub(crate) async fn full() -> laravel::Result<String> {
    let index = docs::index().await?;
    let errors = docs::errors().await?;
    let charter = charter();
    let mut out = String::new();
    let title = title(&charter);
    writeln!(out, "# {title}").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "> {}", summary(&charter)).expect(FMT_INFALLIBLE);
    out.push('\n');
    let origin = origin_with_slash(&index.base_url);
    writeln!(out, "Base URL: {origin}").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(
        out,
        "This is the complete Markdown reference for this API. Fetch [`/llms.txt`](/llms.txt) for the short index."
    )
    .expect(FMT_INFALLIBLE);
    out.push('\n');

    append_page(&mut out, &render_index_page(&index));

    if let Some(page) = docs::section(docs::AUTH_SECTION).await? {
        append_page(&mut out, &render_section(&page));
        for action in &page.actions {
            if let Some(action_page) = docs::section_action(docs::AUTH_SECTION, action.id).await? {
                append_page(&mut out, &render_action(&action_page));
            }
        }
    }

    if let Some(page) = docs::section(docs::USER_SECTION).await? {
        append_page(&mut out, &render_section(&page));
        for action in &page.actions {
            if let Some(action_page) = docs::section_action(docs::USER_SECTION, action.id).await? {
                append_page(&mut out, &render_action(&action_page));
            }
        }
    }

    append_page(&mut out, &render_errors(&errors));

    for resource in &index.nav.resources {
        if let Some(page) = docs::show(&resource.name).await? {
            append_page(&mut out, &render_resource(&page));
            for action in &page.actions {
                if let Some(action_page) = docs::resource_action(&resource.name, action.id).await? {
                    append_page(&mut out, &render_action(&action_page));
                }
            }
        }
    }

    Ok(out)
}

pub(crate) async fn markdown_index() -> laravel::Result<String> {
    Ok(render_index_page(&docs::index().await?))
}

pub(crate) async fn markdown_errors() -> laravel::Result<String> {
    Ok(render_errors(&docs::errors().await?))
}

pub(crate) async fn markdown_show(name: &str) -> laravel::Result<Option<String>> {
    if name == "errors" {
        return Ok(Some(markdown_errors().await?));
    }
    if let Some(page) = docs::section(name).await? {
        return Ok(Some(render_section(&page)));
    }
    Ok(docs::show(name).await?.as_ref().map(render_resource))
}

pub(crate) async fn markdown_action(name: &str, action: &str) -> laravel::Result<Option<String>> {
    if let Some(page) = docs::section_action(name, action).await? {
        return Ok(Some(render_action(&page)));
    }
    Ok(docs::resource_action(name, action).await?.as_ref().map(render_action))
}

/// HTTP `Link` value that points agents at `/llms.txt`, when that route is on.
#[must_use]
pub(crate) fn described_by() -> Option<&'static str> {
    (!charter().disable_llms).then_some(DESCRIBED_BY)
}

/// HTTP `Link` value for a docs page: Markdown alternate plus `/llms.txt`.
#[must_use]
pub(crate) fn page_links(markdown_href: &str) -> Option<String> {
    described_by().map(|described| format!("<{markdown_href}>; rel=\"alternate\"; type=\"text/markdown\", {described}"))
}

#[must_use]
fn markdown_href(html_href: &str) -> String {
    if html_href == "/docs" || html_href == "/docs/" {
        "/docs/index.md".to_string()
    } else if html_href.ends_with(".md") {
        html_href.to_string()
    } else {
        format!("{html_href}.md")
    }
}

fn render_index(page: &IndexPage) -> String {
    let charter = charter();
    let mut out = String::new();
    writeln!(out, "# {}", title(&charter)).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "> {}", summary(&charter)).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "Base URL: {}", origin_with_slash(&page.base_url)).expect(FMT_INFALLIBLE);
    out.push('\n');
    let spec = if page.spec.is_some() {
        "Prefer [`/llms-full.txt`](/llms-full.txt) for the complete Markdown reference, or [`/openapi.json`](/openapi.json) for schemas."
    } else {
        "Prefer [`/llms-full.txt`](/llms-full.txt) for the complete Markdown reference."
    };
    writeln!(
        out,
        "Call `/v1` for records and `/api` for tokens and the current user. {spec} HTTP MCP is at `/mcp` and requires a bearer token."
    ).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "### Calling the API").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(
        out,
        "- Media type for `/v1` is `application/vnd.api+json`. Token and account endpoints under `/api` use `application/json`."
    ).expect(FMT_INFALLIBLE);
    let options = openapi::auth_options();
    if options.mode == AuthMode::Sso {
        writeln!(
            out,
            "- Password login is disabled. Sign in with SSO, then create a token from the web UI or `POST /api/auth/token/session`."
        ).expect(FMT_INFALLIBLE);
    } else {
        writeln!(
            out,
            "- Issue a token with `POST /api/auth/token`, then send `Authorization: Bearer <token>`."
        )
        .expect(FMT_INFALLIBLE);
    }
    if options.allow_signup && options.mode == AuthMode::Password {
        writeln!(out, "- Self-service signup is enabled at `POST /api/users`.").expect(FMT_INFALLIBLE);
    } else {
        writeln!(out, "- Self-service signup is closed.").expect(FMT_INFALLIBLE);
    }
    out.push('\n');

    if let Some(spec) = &page.spec {
        writeln!(out, "## API description").expect(FMT_INFALLIBLE);
        out.push('\n');
        push_link(
            &mut out,
            "OpenAPI JSON",
            spec.json.trim_start_matches('/'),
            "OpenAPI 3.1 document generated from the live registry",
        );
        push_link(
            &mut out,
            "OpenAPI YAML",
            spec.yaml.trim_start_matches('/'),
            "Same spec as YAML",
        );
        push_link(
            &mut out,
            "Full Markdown reference",
            "llms-full.txt",
            "Auth, errors, and every enabled resource",
        );
        out.push('\n');
    } else {
        writeln!(out, "## API description").expect(FMT_INFALLIBLE);
        out.push('\n');
        push_link(
            &mut out,
            "Full Markdown reference",
            "llms-full.txt",
            "Auth, errors, and every enabled resource",
        );
        out.push('\n');
    }

    writeln!(out, "## Getting started").expect(FMT_INFALLIBLE);
    out.push('\n');
    push_link(
        &mut out,
        "Overview",
        "docs/index.md",
        "What this API is and how to call it",
    );
    push_link(
        &mut out,
        "Authentication",
        "docs/authentication.md",
        "Issue and revoke access tokens",
    );
    push_link(&mut out, "User", "docs/user.md", "Current-user endpoints");
    push_link(
        &mut out,
        "Errors",
        "docs/errors.md",
        "JSON:API error document and status codes",
    );
    out.push('\n');

    let resources = page
        .sections
        .iter()
        .find(|section| section.id == "resources")
        .map(|section| section.resources.as_slice())
        .unwrap_or(&[]);
    if !resources.is_empty() {
        writeln!(out, "## Resources").expect(FMT_INFALLIBLE);
        out.push('\n');
        writeln!(
            out,
            "Enabled JSON:API collections. Each link is the Markdown reference for that resource."
        )
        .expect(FMT_INFALLIBLE);
        out.push('\n');
        for resource in resources {
            let notes = resource_notes(resource.description.as_deref(), &resource.name, resource.read_only);
            push_link(&mut out, &resource.label, index_href(&resource.href), &notes);
        }
        out.push('\n');
    }

    if !charter.disable_docs || page.spec.is_some() {
        writeln!(out, "## More").expect(FMT_INFALLIBLE);
        out.push('\n');
        if !charter.disable_docs {
            push_link(&mut out, "HTML docs", "docs", "Human-readable documentation site");
        }
        if page.spec.is_some() {
            push_link(
                &mut out,
                "API catalog",
                ".well-known/api-catalog",
                "RFC 9727 linkset for this API",
            );
        }
        out.push('\n');
    }

    out
}

fn render_index_page(page: &IndexPage) -> String {
    let mut out = String::from(PAGE_PREAMBLE);
    writeln!(out, "# Overview").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "{}", page.description).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "Base URL: `{}`", page.base_url).expect(FMT_INFALLIBLE);
    out.push('\n');
    if let Some(spec) = &page.spec {
        writeln!(
            out,
            "OpenAPI: [{}]({}) · [{}]({})",
            spec.json, spec.json, spec.yaml, spec.yaml
        )
        .expect(FMT_INFALLIBLE);
        out.push('\n');
    }

    for section in &page.sections {
        writeln!(out, "## {}", section.label).expect(FMT_INFALLIBLE);
        out.push('\n');
        writeln!(out, "{}", section.intro).expect(FMT_INFALLIBLE);
        out.push('\n');
        for action in &section.actions {
            push_action_link(&mut out, action);
        }
        for resource in &section.resources {
            let notes = resource_notes(resource.description.as_deref(), &resource.name, resource.read_only);
            push_link(&mut out, &resource.label, markdown_href(&resource.href), &notes);
        }
        if !section.actions.is_empty() || !section.resources.is_empty() {
            out.push('\n');
        }
    }

    out
}

fn render_section(page: &SectionPage) -> String {
    let mut out = String::from(PAGE_PREAMBLE);
    writeln!(out, "# {}", page.section.label).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "{}", page.section.intro).expect(FMT_INFALLIBLE);
    out.push('\n');
    if let Some(object) = &page.object {
        writeln!(out, "## {}", object.title).expect(FMT_INFALLIBLE);
        out.push('\n');
        writeln!(out, "{}", object.summary).expect(FMT_INFALLIBLE);
        out.push('\n');
        write_fields(&mut out, &object.fields);
        write_fence(&mut out, "json", &object.example);
    }
    if !page.actions.is_empty() {
        writeln!(out, "## Actions").expect(FMT_INFALLIBLE);
        out.push('\n');
        for action in &page.actions {
            push_action_link(&mut out, action);
        }
        out.push('\n');
    }
    out
}

fn render_resource(page: &ResourcePage) -> String {
    let mut out = String::from(PAGE_PREAMBLE);
    let resource = &page.resource;
    writeln!(out, "# {}", resource.label).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(
        out,
        "Resource name: `{}`. Collection path: `/v1/{}`.",
        resource.name, resource.name
    )
    .expect(FMT_INFALLIBLE);
    out.push('\n');
    if let Some(description) = resource.description.as_deref().filter(|text| !text.is_empty()) {
        writeln!(out, "{description}").expect(FMT_INFALLIBLE);
        out.push('\n');
    }
    if resource.read_only {
        writeln!(out, "This resource is read-only.").expect(FMT_INFALLIBLE);
        out.push('\n');
    }
    if resource.anonymous {
        writeln!(out, "Anonymous callers may read this resource without a bearer token.").expect(FMT_INFALLIBLE);
        out.push('\n');
    }
    writeln!(out, "## {}", resource.object_title).expect(FMT_INFALLIBLE);
    out.push('\n');
    write_fields(&mut out, &resource.fields);
    write_fence(&mut out, "json", &resource.example);
    if !page.actions.is_empty() {
        writeln!(out, "## Actions").expect(FMT_INFALLIBLE);
        out.push('\n');
        for action in &page.actions {
            push_action_link(&mut out, action);
        }
        out.push('\n');
    }
    out
}

fn render_action(page: &ActionPage) -> String {
    let mut out = String::from(PAGE_PREAMBLE);
    let action = &page.action;
    writeln!(out, "# {} — `{} {}`", action.label, action.method, action.path).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "{}", action.summary).expect(FMT_INFALLIBLE);
    out.push('\n');
    if !action.description.is_empty() && action.description != action.summary {
        writeln!(out, "{}", action.description).expect(FMT_INFALLIBLE);
        out.push('\n');
    }
    writeln!(
        out,
        "Parent: [{}]({})",
        page.parent.label,
        markdown_href(&page.parent.href)
    )
    .expect(FMT_INFALLIBLE);
    out.push('\n');
    write_action_body(&mut out, page, action);
    out
}

fn render_errors(page: &ErrorsPage) -> String {
    let mut out = String::from(PAGE_PREAMBLE);
    writeln!(out, "# Errors").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(
        out,
        "Failed `/v1` and `/api` requests return a JSON:API error document. The HTTP status is the status of the first error."
    ).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "## Error document").expect(FMT_INFALLIBLE);
    out.push('\n');
    write_fields(&mut out, &page.fields);
    for status in &page.statuses {
        writeln!(out, "## {} {}", status.code, status.title).expect(FMT_INFALLIBLE);
        out.push('\n');
        writeln!(out, "{}", status.summary).expect(FMT_INFALLIBLE);
        out.push('\n');
        write_fence(&mut out, "json", &status.example);
    }
    out
}

fn write_action_body(out: &mut String, page: &ActionPage, action: &DocsAction) {
    if !action.parameters.is_empty() {
        writeln!(out, "## Parameters").expect(FMT_INFALLIBLE);
        out.push('\n');
        for parameter in &action.parameters {
            let location = parameter
                .location
                .as_deref()
                .map(|value| format!(" ({value})"))
                .unwrap_or_default();
            let schema = parameter
                .schema
                .as_deref()
                .map(|value| format!(" `{value}`"))
                .unwrap_or_default();
            writeln!(
                out,
                "- `{}`{location}{schema}: {}",
                parameter.name, parameter.description
            )
            .expect(FMT_INFALLIBLE);
        }
        out.push('\n');
    }
    if !action.request_attributes.is_empty() {
        writeln!(out, "## Request attributes").expect(FMT_INFALLIBLE);
        out.push('\n');
        write_fields(out, &action.request_attributes);
    }
    writeln!(out, "## Request").expect(FMT_INFALLIBLE);
    out.push('\n');
    if let Some(request) = &action.request {
        write_fence(out, "sh", &request.curl);
        if let Some(body) = &request.body {
            write_fence(out, "json", body);
        }
    } else {
        write_fence(out, "sh", &default_curl(page, action));
    }
    writeln!(out, "## Response").expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "{}", action.returns.summary).expect(FMT_INFALLIBLE);
    out.push('\n');
    writeln!(out, "Status: {}", action.response.status).expect(FMT_INFALLIBLE);
    out.push('\n');
    if let Some(body) = &action.response.body {
        write_fence(out, "json", body);
    }
    if !action.errors.is_empty() {
        writeln!(out, "## Errors").expect(FMT_INFALLIBLE);
        out.push('\n');
        for code in &action.errors {
            writeln!(out, "- [`{code}`](/docs/errors.md#{code})").expect(FMT_INFALLIBLE);
        }
        out.push('\n');
    }
}

fn write_fields(out: &mut String, fields: &[DocsField]) {
    if fields.is_empty() {
        return;
    }
    for field in fields {
        let required = if field.required { "required" } else { "optional" };
        let sensitive = if field.sensitive { "; sensitive" } else { "" };
        write!(out, "- `{}` ({}, {required}{sensitive})", field.name, field.kind).expect(FMT_INFALLIBLE);
        if let Some(description) = field.description.as_deref().filter(|text| !text.is_empty()) {
            write!(out, " — {}", description.replace('\n', " ")).expect(FMT_INFALLIBLE);
        }
        out.push('\n');
    }
    out.push('\n');
}

fn write_fence(out: &mut String, language: &str, body: &str) {
    writeln!(out, "```{language}").expect(FMT_INFALLIBLE);
    out.push_str(body);
    if !body.ends_with('\n') {
        out.push('\n');
    }
    writeln!(out, "```").expect(FMT_INFALLIBLE);
    out.push('\n');
}

fn push_action_link(out: &mut String, action: &ActionLink) {
    push_link(
        out,
        action.label,
        markdown_href(&action.href),
        &format!("`{} {}`. {}", action.method, action.path, action.summary),
    );
}

fn push_link(out: &mut String, name: &str, url: impl AsRef<str>, notes: &str) {
    let url = url.as_ref();
    if notes.is_empty() {
        writeln!(out, "- [{name}]({url})").expect(FMT_INFALLIBLE);
    } else {
        writeln!(out, "- [{name}]({url}): {notes}").expect(FMT_INFALLIBLE);
    }
}

fn default_curl(page: &ActionPage, action: &DocsAction) -> String {
    let origin = openapi::origin();
    let url = format!("{}{}", origin.trim_end_matches('/'), action.path);
    let mut lines = vec![format!("curl -X {} {url}", action.method)];
    if needs_bearer(page, action) {
        lines.push("-H \"Authorization: Bearer {token}\"".to_string());
    }
    lines.join(" \\\n  ")
}

fn needs_bearer(page: &ActionPage, action: &DocsAction) -> bool {
    match page.parent.id.as_str() {
        docs::AUTH_SECTION => action.id == "revoke-token",
        docs::USER_SECTION => action.id != "sign-up",
        _ => true,
    }
}

fn append_page(out: &mut String, page: &str) {
    out.push_str(&demote_headings(page));
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
}

fn demote_headings(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len() + 16);
    let mut in_fence = false;
    for line in markdown.lines() {
        if line.starts_with("```") {
            in_fence = !in_fence;
            out.push_str(line);
        } else if !in_fence && line.starts_with('#') {
            out.push('#');
            out.push_str(line);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn index_href(html_href: &str) -> String {
    let mut href = markdown_href(html_href);
    if href.starts_with('/') {
        href.remove(0);
    }
    href
}

fn resource_notes(description: Option<&str>, name: &str, read_only: bool) -> String {
    let mut notes = description
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("JSON:API collection at `/v1/{name}`"));
    if read_only {
        if !notes.ends_with(['.', '!', '?']) {
            notes.push('.');
        }
        notes.push_str(" Read-only.");
    }
    notes
}

fn title(charter: &Charter) -> String {
    charter
        .llms_title()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| laravel::config().app.name.clone())
}

fn summary(charter: &Charter) -> String {
    if let Some(summary) = charter.llms_summary() {
        return summary.to_string();
    }

    let options = openapi::auth_options();
    let auth = if options.mode == AuthMode::Sso {
        "Password login is disabled; sign in with SSO, then create a bearer token."
    } else {
        "Authenticate with `Authorization: Bearer <token>`."
    };
    format!(
        "JSON:API HTTP API for this Charter install. Records live under `/v1` as `application/vnd.api+json`. {auth}"
    )
}

fn origin_with_slash(base: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    format!("{base}/")
}

fn charter() -> Charter {
    laravel::config().section::<Charter>().clone()
}
