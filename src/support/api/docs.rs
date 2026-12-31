//! Human-readable docs for auth, account, and enabled resources.

use std::fmt::{self, Write as _};
use std::str::FromStr;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::openapi::{self, Names};
use super::query::{self, Column, Op, SystemColumn};
use crate::config::charter::Charter;
use crate::support::registry::{FieldDef, FieldKind, Registry, ResourceDef};
use crate::support::sensitive::MASK;

const JSON_API: &str = "application/vnd.api+json";
const JSON: &str = "application/json";

const READ_ERRORS: &[&str] = &["400", "401", "403"];
const GET_ERRORS: &[&str] = &["400", "401", "403", "404"];
const CREATE_ERRORS: &[&str] = &["400", "401", "403", "409", "415", "422"];
const WRITE_ERRORS: &[&str] = &["400", "401", "403", "404", "409", "415", "422"];
const DELETE_ERRORS: &[&str] = &["401", "403", "404"];

pub(crate) const AUTH_SECTION: &str = "authentication";
pub(crate) const USER_SECTION: &str = "user";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IndexPage {
    pub(crate) nav: DocsNav,
    pub(crate) base_url: String,
    pub(crate) description: String,
    pub(crate) sections: Vec<OverviewSection>,
    pub(crate) spec: Option<SpecLinks>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SectionPage {
    pub(crate) nav: DocsNav,
    pub(crate) section: SectionMeta,
    pub(crate) object: Option<SectionObject>,
    pub(crate) actions: Vec<ActionLink>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionPage {
    pub(crate) nav: DocsNav,
    pub(crate) parent: ParentLink,
    pub(crate) action: DocsAction,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourcePage {
    pub(crate) nav: DocsNav,
    pub(crate) resource: ResourceDetail,
    pub(crate) actions: Vec<ActionLink>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ErrorsPage {
    pub(crate) nav: DocsNav,
    pub(crate) fields: Vec<DocsField>,
    pub(crate) statuses: Vec<ErrorStatus>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ErrorStatus {
    pub(crate) code: &'static str,
    pub(crate) title: &'static str,
    pub(crate) summary: &'static str,
    pub(crate) example: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParentLink {
    pub(crate) id: String,
    pub(crate) index: Option<&'static str>,
    pub(crate) label: String,
    pub(crate) href: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocsNav {
    pub(crate) authentication: NavGroup,
    pub(crate) user: NavGroup,
    pub(crate) resources: Vec<NavResource>,
    pub(crate) spec: Option<SpecLinks>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NavGroup {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) href: String,
    pub(crate) object: bool,
    pub(crate) actions: Vec<ActionLink>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NavResource {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) read_only: bool,
    pub(crate) href: String,
    pub(crate) actions: Vec<ActionLink>,
    pub(crate) fields: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionLink {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) summary: String,
    pub(crate) href: String,
}

/// Stable docs action id — URL slug and Laravel-style nav label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocsActionKind {
    List,
    Get,
    Create,
    Replace,
    Update,
    Delete,
    IssueToken,
    RevokeToken,
    IssueTokenFromSession,
    SignUp,
    UpdatePassword,
}

impl DocsActionKind {
    /// Path segment and serialized `id` field.
    const fn slug(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Get => "get",
            Self::Create => "create",
            Self::Replace => "replace",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::IssueToken => "issue-token",
            Self::RevokeToken => "revoke-token",
            Self::IssueTokenFromSession => "issue-token-from-session",
            Self::SignUp => "sign-up",
            Self::UpdatePassword => "update-password",
        }
    }

    /// Sidebar / breadcrumb label.
    const fn label(self) -> &'static str {
        match self {
            Self::List => "List",
            Self::Get => "Show",
            Self::Create => "Create",
            Self::Replace => "Replace",
            Self::Update => "Update",
            Self::Delete => "Delete",
            Self::IssueToken => "Issue token",
            Self::RevokeToken => "Revoke token",
            Self::IssueTokenFromSession => "Issue from session",
            Self::SignUp => "Sign up",
            Self::UpdatePassword => "Update password",
        }
    }
}

impl fmt::Display for DocsActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for DocsActionKind {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "list" => Ok(Self::List),
            "get" => Ok(Self::Get),
            "create" => Ok(Self::Create),
            "replace" => Ok(Self::Replace),
            "update" => Ok(Self::Update),
            "delete" => Ok(Self::Delete),
            "issue-token" => Ok(Self::IssueToken),
            "revoke-token" => Ok(Self::RevokeToken),
            "issue-token-from-session" => Ok(Self::IssueTokenFromSession),
            "sign-up" => Ok(Self::SignUp),
            "update-password" => Ok(Self::UpdatePassword),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewSection {
    pub(crate) id: String,
    pub(crate) index: &'static str,
    pub(crate) label: String,
    pub(crate) intro: String,
    pub(crate) href: String,
    pub(crate) actions: Vec<ActionLink>,
    pub(crate) resources: Vec<ResourceSummary>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SectionMeta {
    pub(crate) id: &'static str,
    pub(crate) index: &'static str,
    pub(crate) label: &'static str,
    pub(crate) intro: String,
    pub(crate) href: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SectionObject {
    pub(crate) title: String,
    pub(crate) summary: String,
    pub(crate) status: u16,
    pub(crate) fields: Vec<DocsField>,
    pub(crate) example: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct SpecLinks {
    pub(crate) json: &'static str,
    pub(crate) yaml: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourceSummary {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) description: Option<String>,
    pub(crate) read_only: bool,
    pub(crate) href: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourceDetail {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) singular: String,
    pub(crate) object_title: String,
    pub(crate) description: Option<String>,
    pub(crate) read_only: bool,
    pub(crate) anonymous: bool,
    pub(crate) href: String,
    pub(crate) fields: Vec<DocsField>,
    pub(crate) returns: Vec<ReturnRow>,
    pub(crate) example: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReturnRow {
    pub(crate) attribute: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) required: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocsField {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) required: bool,
    pub(crate) sensitive: bool,
    pub(crate) description: Option<String>,
    pub(crate) enum_values: Vec<String>,
    pub(crate) relation_resource: Option<String>,
    pub(crate) searchable: bool,
    pub(crate) writable: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocsFilter {
    pub(crate) field: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) operators: Vec<String>,
    pub(crate) sensitive: bool,
    pub(crate) enum_values: Vec<String>,
    pub(crate) relation_resource: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocsAction {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) summary: String,
    pub(crate) description: String,
    pub(crate) href: String,
    pub(crate) parameters: Vec<DocsParameter>,
    pub(crate) filters: Vec<DocsFilter>,
    pub(crate) request: DocsRequest,
    pub(crate) request_attributes: Vec<DocsField>,
    pub(crate) response: DocsResponse,
    pub(crate) returns: DocsReturns,
    pub(crate) errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DocsReturns {
    pub(crate) summary: String,
    pub(crate) rows: Vec<ReturnRow>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DocsParameter {
    pub(crate) name: String,
    pub(crate) description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) schema: Option<String>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub(crate) location: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DocsRequest {
    pub(crate) curl: String,
    pub(crate) body: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DocsResponse {
    pub(crate) status: u16,
    pub(crate) body: Option<String>,
}

struct Catalog {
    resources: Vec<Arc<ResourceDef>>,
    names: Vec<Names>,
}

/// Props for `docs/Index`.
pub(crate) async fn index() -> laravel::Result<IndexPage> {
    let catalog = catalog().await?;
    let base = server_base();
    let options = openapi::auth_options();
    let auth_actions = auth_actions(&base, &options);
    let user_actions = user_actions(&base, &options);
    let nav = build_nav(&catalog, &base, &auth_actions, &user_actions);

    let resources = catalog
        .resources
        .iter()
        .zip(&catalog.names)
        .map(|(resource, names)| ResourceSummary {
            name: resource.name.clone(),
            label: readable_label(&names.label_plural),
            description: resource.description.clone(),
            read_only: resource.read_only,
            href: resource_href(&resource.name),
        })
        .collect::<Vec<_>>();

    Ok(IndexPage {
        nav,
        base_url: base,
        description: openapi::info_description(),
        sections: vec![
            OverviewSection {
                id: AUTH_SECTION.to_string(),
                index: "01",
                label: "Authentication".to_string(),
                intro: auth_intro(&options),
                href: section_href(AUTH_SECTION),
                actions: action_links(&auth_actions),
                resources: Vec::new(),
            },
            OverviewSection {
                id: USER_SECTION.to_string(),
                index: "02",
                label: "User".to_string(),
                intro: user_intro(&options),
                href: section_href(USER_SECTION),
                actions: action_links(&user_actions),
                resources: Vec::new(),
            },
            OverviewSection {
                id: "resources".to_string(),
                index: "03",
                label: "Resources".to_string(),
                intro: "Each enabled resource has JSON:API record endpoints. `GET /v1` lists the enabled resources the caller can read and returns `application/vnd.api+json`. An unauthenticated request returns 401 when no resource allows anonymous access.".to_string(),
                href: "/docs".to_string(),
                actions: Vec::new(),
                resources,
            },
        ],
        spec: spec_links(),
    })
}

/// Props for `docs/errors`. The error document is the same on every endpoint.
pub(crate) async fn errors() -> laravel::Result<ErrorsPage> {
    let catalog = catalog().await?;
    let base = server_base();
    let options = openapi::auth_options();
    let nav = build_nav(
        &catalog,
        &base,
        &auth_actions(&base, &options),
        &user_actions(&base, &options),
    );

    Ok(ErrorsPage {
        nav,
        fields: error_fields(),
        statuses: error_statuses(catalog.resources.first().map(Arc::as_ref)),
    })
}

/// Props for `docs/authentication` or `docs/user`.
pub(crate) async fn section(id: &str) -> laravel::Result<Option<SectionPage>> {
    let Some(meta) = section_meta(id) else {
        return Ok(None);
    };

    let catalog = catalog().await?;
    let base = server_base();
    let options = openapi::auth_options();
    let actions = section_actions(id, &base, &options);
    let nav = build_nav(
        &catalog,
        &base,
        &auth_actions(&base, &options),
        &user_actions(&base, &options),
    );

    let object = match id {
        AUTH_SECTION => Some(token_object()),
        USER_SECTION => Some(user_object()),
        _ => None,
    };

    Ok(Some(SectionPage {
        nav,
        section: meta,
        object,
        actions: action_links(&actions),
    }))
}

/// Props for `docs/authentication/{action}` or `docs/user/{action}`.
pub(crate) async fn section_action(section_id: &str, action_id: &str) -> laravel::Result<Option<ActionPage>> {
    let Some(meta) = section_meta(section_id) else {
        return Ok(None);
    };

    // INTENTIONAL: an unknown action id is a missing docs page, not a server error.
    let Ok(kind) = action_id.parse::<DocsActionKind>() else {
        return Ok(None);
    };

    let catalog = catalog().await?;
    let base = server_base();
    let options = openapi::auth_options();
    let actions = section_actions(section_id, &base, &options);
    let Some(action) = actions.into_iter().find(|action| action.id == kind.slug()) else {
        return Ok(None);
    };
    let nav = build_nav(
        &catalog,
        &base,
        &auth_actions(&base, &options),
        &user_actions(&base, &options),
    );

    Ok(Some(ActionPage {
        nav,
        parent: ParentLink {
            id: meta.id.to_string(),
            index: Some(meta.index),
            label: meta.label.to_string(),
            href: meta.href,
        },
        action,
    }))
}

/// Props for `docs/{resource}`. `None` when unknown or disabled.
pub(crate) async fn show(name: &str) -> laravel::Result<Option<ResourcePage>> {
    if section_meta(name).is_some() {
        return Ok(None);
    }

    let catalog = catalog().await?;
    let Some(index) = catalog.resources.iter().position(|resource| resource.name == name) else {
        return Ok(None);
    };

    let base = server_base();
    let options = openapi::auth_options();
    let resource = &catalog.resources[index];
    let names = &catalog.names[index];
    let actions = resource_actions(resource, names, &base);
    let nav = build_nav(
        &catalog,
        &base,
        &auth_actions(&base, &options),
        &user_actions(&base, &options),
    );

    let fields = resource
        .fields
        .iter()
        .map(|field| field_page(field))
        .collect::<Vec<_>>();
    let singular = readable_label(&names.label_singular);

    Ok(Some(ResourcePage {
        nav,
        resource: ResourceDetail {
            name: resource.name.clone(),
            label: readable_label(&names.label_plural),
            singular: singular.clone(),
            object_title: format!("The {singular} object"),
            description: resource.description.clone(),
            read_only: resource.read_only,
            anonymous: resource.allow_anonymous_access,
            href: resource_href(&resource.name),
            returns: return_rows(resource, &fields),
            example: pretty(&single_document(resource, true, AttributeSet::Response)),
            fields,
        },
        actions: action_links(&actions),
    }))
}

/// Props for `docs/{resource}/{action}`.
pub(crate) async fn resource_action(name: &str, action_id: &str) -> laravel::Result<Option<ActionPage>> {
    if section_meta(name).is_some() {
        return Ok(None);
    }

    let catalog = catalog().await?;
    let Some(index) = catalog.resources.iter().position(|resource| resource.name == name) else {
        return Ok(None);
    };

    let base = server_base();
    let options = openapi::auth_options();
    let resource = &catalog.resources[index];
    let names = &catalog.names[index];
    // INTENTIONAL: an unknown action id is a missing docs page, not a server error.
    let Ok(kind) = action_id.parse::<DocsActionKind>() else {
        return Ok(None);
    };
    let actions = resource_actions(resource, names, &base);
    let Some(action) = actions.into_iter().find(|action| action.id == kind.slug()) else {
        return Ok(None);
    };
    let nav = build_nav(
        &catalog,
        &base,
        &auth_actions(&base, &options),
        &user_actions(&base, &options),
    );

    Ok(Some(ActionPage {
        nav,
        parent: ParentLink {
            id: resource.name.clone(),
            index: None,
            label: readable_label(&names.label_plural),
            href: resource_href(&resource.name),
        },
        action,
    }))
}

fn section_meta(id: &str) -> Option<SectionMeta> {
    let options = openapi::auth_options();
    match id {
        AUTH_SECTION => Some(SectionMeta {
            id: AUTH_SECTION,
            index: "01",
            label: "Authentication",
            intro: auth_intro(&options),
            href: section_href(AUTH_SECTION),
        }),
        USER_SECTION => Some(SectionMeta {
            id: USER_SECTION,
            index: "02",
            label: "User",
            intro: user_intro(&options),
            href: section_href(USER_SECTION),
        }),
        _ => None,
    }
}

fn section_actions(id: &str, base: &str, options: &openapi::AuthOptions) -> Vec<DocsAction> {
    match id {
        AUTH_SECTION => auth_actions(base, options),
        USER_SECTION => user_actions(base, options),
        _ => Vec::new(),
    }
}

fn auth_intro(options: &openapi::AuthOptions) -> String {
    let mode = if options.mode == crate::config::charter::AuthMode::Password {
        "This server uses password login"
    } else {
        "This server uses single sign-on"
    };
    let signup = if options.allow_signup {
        "Signup is open"
    } else {
        "Signup is closed"
    };
    format!("{mode}. {signup}.")
}

fn user_intro(options: &openapi::AuthOptions) -> String {
    if options.allow_signup && options.mode == crate::config::charter::AuthMode::Password {
        "Read and update the signed-in account. You can also create an account.".to_string()
    } else {
        "Read and update the signed-in account over `/api/user`.".to_string()
    }
}

async fn catalog() -> laravel::Result<Catalog> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let mut resources = snapshot
        .resources()
        .filter(|resource| resource.enabled)
        .cloned()
        .collect::<Vec<_>>();
    resources.sort_by(|left, right| left.name.cmp(&right.name));

    let refs = resources.iter().map(Arc::as_ref).collect::<Vec<_>>();
    let names = openapi::resource_names(&refs);

    Ok(Catalog { resources, names })
}

fn build_nav(catalog: &Catalog, base: &str, auth: &[DocsAction], user: &[DocsAction]) -> DocsNav {
    DocsNav {
        authentication: NavGroup {
            id: AUTH_SECTION,
            label: "Authentication",
            href: section_href(AUTH_SECTION),
            object: true,
            actions: action_links(auth),
        },
        user: NavGroup {
            id: USER_SECTION,
            label: "User",
            href: section_href(USER_SECTION),
            object: true,
            actions: action_links(user),
        },
        resources: catalog
            .resources
            .iter()
            .zip(&catalog.names)
            .map(|(resource, names)| {
                let actions = resource_actions(resource, names, base);
                NavResource {
                    name: resource.name.clone(),
                    label: readable_label(&names.label_plural),
                    read_only: resource.read_only,
                    href: resource_href(&resource.name),
                    actions: action_links(&actions),
                    fields: resource.fields.iter().map(|field| field.name.clone()).collect(),
                }
            })
            .collect(),
        spec: spec_links(),
    }
}

fn action_links(actions: &[DocsAction]) -> Vec<ActionLink> {
    actions
        .iter()
        .map(|action| ActionLink {
            id: action.id,
            label: action.label,
            method: action.method.clone(),
            path: action.path.clone(),
            summary: action.summary.clone(),
            href: action.href.clone(),
        })
        .collect()
}

fn spec_links() -> Option<SpecLinks> {
    if laravel::config().section::<Charter>().disable_openapi {
        None
    } else {
        Some(SpecLinks {
            json: "/openapi.json",
            yaml: "/openapi.yaml",
        })
    }
}

fn server_base() -> String {
    openapi::origin().trim_end_matches('/').to_string()
}

fn section_href(id: &str) -> String {
    format!("/docs/{id}")
}

fn section_action_href(section: &str, action: DocsActionKind) -> String {
    format!("/docs/{section}/{action}")
}

fn resource_href(name: &str) -> String {
    format!("/docs/{name}")
}

fn resource_action_href(name: &str, action: DocsActionKind) -> String {
    format!("/docs/{name}/{action}")
}

fn readable_label(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn resource_actions(resource: &ResourceDef, names: &Names, base: &str) -> Vec<DocsAction> {
    let bearer = !resource.allow_anonymous_access;
    let collection = format!("/v1/{}", resource.name);
    let item = format!("/v1/{}/{{id}}", resource.name);
    let phrase = names.singular_phrase();
    let fields = resource
        .fields
        .iter()
        .map(|field| field_page(field))
        .collect::<Vec<_>>();
    let record = record_returns(resource, &fields, &names.label_singular);
    let list = list_returns(resource, &fields, &names.label_plural);
    let write_attributes = write_request_attributes(resource, &fields, false);
    let patch_attributes = write_request_attributes(resource, &fields, true);
    let mut actions = Vec::with_capacity(if resource.read_only { 2 } else { 6 });

    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::List),
        Operation {
            id: DocsActionKind::List,
            method: "GET",
            path: &collection,
            summary: format!("List {}", names.label_plural),
            description: openapi::list_description(resource),
            parameters: parameters(openapi::list_parameters(resource)),
            filters: list_filters(resource),
            body: None,
            status: 200,
            response_body: Some(list_document(resource)),
            request_attributes: Vec::new(),
            returns: list,
            errors: READ_ERRORS,
            bearer,
        },
    ));
    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::Get),
        Operation {
            id: DocsActionKind::Get,
            method: "GET",
            path: &item,
            summary: format!("Get {phrase}"),
            description: format!(
                "{} The record id is the `{{id}}` path segment.",
                openapi::get_description(resource, &names.label_singular)
            ),
            parameters: parameters(openapi::get_parameters(resource)),
            filters: Vec::new(),
            body: None,
            status: 200,
            response_body: Some(single_document(resource, true, AttributeSet::Response)),
            request_attributes: Vec::new(),
            returns: record.clone(),
            errors: GET_ERRORS,
            bearer,
        },
    ));

    if resource.read_only {
        return actions;
    }

    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::Create),
        Operation {
            id: DocsActionKind::Create,
            method: "POST",
            path: &collection,
            summary: format!("Create {phrase}"),
            description: format!(
                "Creates {phrase}. Requires `Content-Type: application/vnd.api+json`. Responds with 201 Created and a Location header of `/v1/{}/{{id}}`.",
                resource.name
            ),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: Some(RequestBody::new(
                JSON_API,
                single_document(resource, false, AttributeSet::Write),
            )),
            status: 201,
            response_body: Some(single_document(resource, true, AttributeSet::Response)),
            request_attributes: write_attributes.clone(),
            returns: record.clone(),
            errors: CREATE_ERRORS,
            bearer,
        },
    ));
    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::Replace),
        Operation {
            id: DocsActionKind::Replace,
            method: "PUT",
            path: &item,
            summary: format!("Replace {phrase}"),
            description: "Replaces the record. Omitted fields without a default are cleared. Omitted fields the caller cannot read or write keep their values. Requires `Content-Type: application/vnd.api+json`. The record id is the `{id}` path segment.".to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: Some(RequestBody::new(
                JSON_API,
                single_document(resource, true, AttributeSet::Write),
            )),
            status: 200,
            response_body: Some(single_document(resource, true, AttributeSet::Response)),
            request_attributes: write_attributes,
            returns: record.clone(),
            errors: WRITE_ERRORS,
            bearer,
        },
    ));
    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::Update),
        Operation {
            id: DocsActionKind::Update,
            method: "PATCH",
            path: &item,
            summary: format!("Update {phrase}"),
            description: "Merges the attributes sent. At least one attribute is required. Requires `Content-Type: application/vnd.api+json`. The record id is the `{id}` path segment.".to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: Some(RequestBody::new(
                JSON_API,
                single_document(resource, true, AttributeSet::Patch),
            )),
            status: 200,
            response_body: Some(single_document(resource, true, AttributeSet::Response)),
            request_attributes: patch_attributes,
            returns: record,
            errors: WRITE_ERRORS,
            bearer,
        },
    ));
    actions.push(operation(
        base,
        resource_action_href(&resource.name, DocsActionKind::Delete),
        Operation {
            id: DocsActionKind::Delete,
            method: "DELETE",
            path: &item,
            summary: format!("Delete {phrase}"),
            description: format!("Deletes {phrase}. The record id is the `{{id}}` path segment."),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: None,
            status: 204,
            response_body: None,
            request_attributes: Vec::new(),
            returns: empty_returns(),
            errors: DELETE_ERRORS,
            bearer,
        },
    ));

    actions
}

fn auth_actions(base: &str, options: &openapi::AuthOptions) -> Vec<DocsAction> {
    use crate::config::charter::AuthMode;

    let mut actions = Vec::with_capacity(3);
    let password = options.mode == AuthMode::Password;

    let token = token_returns();

    if password {
        actions.push(operation(
            base,
            section_action_href(AUTH_SECTION, DocsActionKind::IssueToken),
            Operation {
                id: DocsActionKind::IssueToken,
                method: "POST",
                path: "/api/auth/token",
                summary: "Issue an access token with email and password".to_string(),
                description: "Exchange an email and password for a bearer token. Requires a JSON Content-Type. Rate limited to 10 requests per minute.".to_string(),
                parameters: Vec::new(),
                filters: Vec::new(),
                body: Some(RequestBody::new(
                    JSON,
                    json!({
                        "email": "ada@example.com",
                        "password": "password",
                        "name": "api",
                    }),
                )),
                status: 201,
                response_body: Some(token_document()),
                request_attributes: Vec::new(),
                returns: token.clone(),
                errors: &["400", "401", "415", "422", "429"],
                bearer: false,
            },
        ));
    }

    actions.push(operation(
        base,
        section_action_href(AUTH_SECTION, DocsActionKind::RevokeToken),
        Operation {
            id: DocsActionKind::RevokeToken,
            method: "DELETE",
            path: "/api/auth/token",
            summary: "Revoke the Bearer access token".to_string(),
            description: "Revokes the access token sent as the bearer credential.".to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: None,
            status: 204,
            response_body: None,
            request_attributes: Vec::new(),
            returns: empty_returns(),
            errors: &["401"],
            bearer: true,
        },
    ));

    actions.push(operation(
        base,
        section_action_href(AUTH_SECTION, DocsActionKind::IssueTokenFromSession),
        Operation {
            id: DocsActionKind::IssueTokenFromSession,
            method: "POST",
            path: "/api/auth/token/session",
            summary: "Issue an access token for the current web session".to_string(),
            description: "Requires a web session cookie from the login UI. CSRF applies. A body without a JSON Content-Type returns 415.".to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: Some(RequestBody::new(JSON, json!({ "name": "api" }))),
            status: 201,
            response_body: Some(token_document()),
            request_attributes: Vec::new(),
            returns: token,
            errors: &["401", "415"],
            bearer: false,
        },
    ));

    actions
}

fn user_actions(base: &str, options: &openapi::AuthOptions) -> Vec<DocsAction> {
    use crate::config::charter::AuthMode;

    let mut actions = Vec::with_capacity(4);
    let password = options.mode == AuthMode::Password;
    let user = user_returns();

    if password && options.allow_signup {
        actions.push(operation(
            base,
            section_action_href(USER_SECTION, DocsActionKind::SignUp),
            Operation {
                id: DocsActionKind::SignUp,
                method: "POST",
                path: "/api/users",
                summary: "Create a user account".to_string(),
                description: "Creates a user account when `CHARTER_ALLOW_SIGNUP` is enabled. Requires a JSON Content-Type. Rate limited to 10 requests per minute.".to_string(),
                parameters: Vec::new(),
                filters: Vec::new(),
                body: Some(RequestBody::new(
                    JSON,
                    json!({
                        "name": "Ada Lovelace",
                        "email": "ada@example.com",
                        "password": "password",
                    }),
                )),
                status: 201,
                response_body: Some(user_document()),
                request_attributes: Vec::new(),
                returns: user.clone(),
                errors: &["400", "403", "409", "415", "422", "429"],
                bearer: false,
            },
        ));
    }

    actions.push(operation(
        base,
        section_action_href(USER_SECTION, DocsActionKind::Get),
        Operation {
            id: DocsActionKind::Get,
            method: "GET",
            path: "/api/user",
            summary: "Get the authenticated user".to_string(),
            description: "Returns the authenticated user's profile and roles.".to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: None,
            status: 200,
            response_body: Some(user_document()),
            request_attributes: Vec::new(),
            returns: user.clone(),
            errors: &["401"],
            bearer: true,
        },
    ));
    actions.push(operation(
        base,
        section_action_href(USER_SECTION, DocsActionKind::Update),
        Operation {
            id: DocsActionKind::Update,
            method: "PATCH",
            path: "/api/user",
            summary: "Update the authenticated user's name or email".to_string(),
            description:
                "Updates the authenticated user's name or email. A body without a JSON Content-Type returns 415."
                    .to_string(),
            parameters: Vec::new(),
            filters: Vec::new(),
            body: Some(RequestBody::new(
                JSON,
                json!({
                    "name": "Ada Lovelace",
                    "email": "ada@example.com",
                }),
            )),
            status: 200,
            response_body: Some(user_document()),
            request_attributes: Vec::new(),
            returns: user,
            errors: &["400", "401", "409", "415", "422"],
            bearer: true,
        },
    ));

    if password {
        actions.push(operation(
            base,
            section_action_href(USER_SECTION, DocsActionKind::UpdatePassword),
            Operation {
                id: DocsActionKind::UpdatePassword,
                method: "PUT",
                path: "/api/user/password",
                summary: "Change the authenticated user's password".to_string(),
                description: "Changes the authenticated user's password. A wrong current password returns 422. 401 means the bearer token is missing, invalid, expired, or revoked. A body without a JSON Content-Type returns 415.".to_string(),
                parameters: Vec::new(),
                filters: Vec::new(),
                body: Some(RequestBody::new(
                    JSON,
                    json!({
                        "current_password": "password",
                        "password": "new-password",
                    }),
                )),
                status: 204,
                response_body: None,
                request_attributes: Vec::new(),
                returns: empty_returns(),
                errors: &["400", "401", "415", "422"],
                bearer: true,
            },
        ));
    }

    actions
}

fn token_object() -> SectionObject {
    SectionObject {
        title: "The access token object".to_string(),
        summary: "Issuing a token returns this object. Send `access_token` as `Authorization: Bearer <token>`."
            .to_string(),
        status: 201,
        fields: vec![
            plain_docs_field("access_token", "string", true, "The bearer credential."),
            plain_docs_field("token_type", "string", true, "Always `Bearer`."),
            plain_docs_field("expires_at", "datetime", true, "When the token stops being accepted."),
        ],
        example: pretty(&token_document()),
    }
}

fn token_document() -> Value {
    json!({
        "access_token": "charter_example_token",
        "token_type": "Bearer",
        "expires_at": openapi::EXAMPLE_TIMESTAMP,
    })
}

fn user_object() -> SectionObject {
    SectionObject {
        title: "The user object".to_string(),
        summary: "Reading the current user returns this object.".to_string(),
        status: 200,
        fields: vec![
            plain_docs_field("id", "uuid", true, "User id."),
            plain_docs_field("name", "string", true, "Display name."),
            plain_docs_field("email", "string", true, "Email address."),
            plain_docs_field(
                "email_verified_at",
                "datetime | null",
                false,
                "When the email was verified.",
            ),
            plain_docs_field(
                "provider",
                "string | null",
                false,
                "SSO provider, or null for a password account.",
            ),
            plain_docs_field("created_at", "datetime", true, "When the account was created."),
            plain_docs_field("updated_at", "datetime", true, "When the account was last updated."),
            plain_docs_field(
                "roles",
                "array of { id, name }",
                true,
                "Assigned roles. Each item has `id` and `name`.",
            ),
        ],
        example: pretty(&user_document()),
    }
}

fn user_document() -> Value {
    json!({
        "id": openapi::EXAMPLE_UUID,
        "name": "Ada Lovelace",
        "email": "ada@example.com",
        "email_verified_at": openapi::EXAMPLE_TIMESTAMP,
        "provider": null,
        "created_at": openapi::EXAMPLE_TIMESTAMP,
        "updated_at": openapi::EXAMPLE_TIMESTAMP,
        "roles": [{
            "id": openapi::EXAMPLE_UUID,
            "name": "member",
        }],
    })
}

struct RequestBody<'a> {
    content_type: &'a str,
    value: Value,
}

impl<'a> RequestBody<'a> {
    fn new(content_type: &'a str, value: Value) -> Self {
        Self { content_type, value }
    }
}

struct Operation<'a> {
    id: DocsActionKind,
    method: &'a str,
    path: &'a str,
    summary: String,
    description: String,
    parameters: Vec<DocsParameter>,
    filters: Vec<DocsFilter>,
    body: Option<RequestBody<'a>>,
    status: u16,
    response_body: Option<Value>,
    request_attributes: Vec<DocsField>,
    returns: DocsReturns,
    errors: &'a [&'a str],
    bearer: bool,
}

fn operation(base: &str, href: String, operation: Operation<'_>) -> DocsAction {
    let url = format!("{base}{}", operation.path);
    let request = match operation.body.as_ref() {
        Some(request_body) => {
            let body = pretty(&request_body.value);
            DocsRequest {
                curl: curl(
                    operation.method,
                    &url,
                    operation.bearer,
                    Some(request_body.content_type),
                    Some(&body),
                ),
                body: Some(body),
            }
        }
        None => DocsRequest {
            curl: curl(operation.method, &url, operation.bearer, None, None),
            body: None,
        },
    };

    DocsAction {
        id: operation.id.slug(),
        label: operation.id.label(),
        method: operation.method.to_string(),
        path: operation.path.to_string(),
        summary: operation.summary,
        description: operation.description,
        href,
        parameters: operation.parameters,
        filters: operation.filters,
        request,
        request_attributes: operation.request_attributes,
        response: DocsResponse {
            status: operation.status,
            body: operation.response_body.as_ref().map(pretty),
        },
        returns: operation.returns,
        errors: operation.errors.iter().map(|code| (*code).to_string()).collect(),
    }
}

fn write_request_attributes(resource: &ResourceDef, fields: &[DocsField], patch: bool) -> Vec<DocsField> {
    fields
        .iter()
        .map(|field| {
            let mut field = field.clone();
            if patch {
                field.required = false;
            } else if let Some(definition) = resource.field(&field.name) {
                field.required = definition.required && definition.default_value.is_none();
            }
            if let Some(definition) = resource.field(&field.name)
                && definition.kind == FieldKind::Enum
            {
                field.enum_values = openapi::writable_enum_values(definition);
            }
            if field.sensitive {
                let note = format!("Send the plaintext value. Charter refuses `{MASK}`.");
                field.description = Some(match field.description {
                    Some(description) => format!("{description}\n{note}"),
                    None => note,
                });
            }
            field
        })
        .collect()
}

fn empty_returns() -> DocsReturns {
    DocsReturns {
        summary: "Empty body.".to_string(),
        rows: Vec::new(),
    }
}

fn record_returns(resource: &ResourceDef, fields: &[DocsField], singular: &str) -> DocsReturns {
    DocsReturns {
        summary: format!("Returns the {singular} object."),
        rows: return_rows(resource, fields),
    }
}

fn list_returns(resource: &ResourceDef, fields: &[DocsField], plural: &str) -> DocsReturns {
    let mut rows = vec![
        ReturnRow {
            attribute: "data".to_string(),
            kind: format!("array of {plural} objects"),
            required: true,
        },
        ReturnRow {
            attribute: "meta.limit".to_string(),
            kind: "number".to_string(),
            required: true,
        },
        ReturnRow {
            attribute: "meta.offset".to_string(),
            kind: "number".to_string(),
            required: true,
        },
        ReturnRow {
            attribute: "meta.total".to_string(),
            kind: "number".to_string(),
            required: true,
        },
    ];
    rows.extend(return_rows(resource, fields).into_iter().map(|row| ReturnRow {
        attribute: format!("data[].{}", row.attribute),
        kind: row.kind,
        required: row.required,
    }));

    DocsReturns {
        summary: format!("Returns a page of {plural} under `data`, with paging under `meta`."),
        rows,
    }
}

fn token_returns() -> DocsReturns {
    DocsReturns {
        summary: "Returns the issued access token.".to_string(),
        rows: vec![
            ReturnRow {
                attribute: "access_token".to_string(),
                kind: "string".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "token_type".to_string(),
                kind: "string (\"Bearer\")".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "expires_at".to_string(),
                kind: "datetime".to_string(),
                required: true,
            },
        ],
    }
}

fn user_returns() -> DocsReturns {
    DocsReturns {
        summary: "Returns the user profile.".to_string(),
        rows: vec![
            ReturnRow {
                attribute: "id".to_string(),
                kind: "uuid".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "name".to_string(),
                kind: "string".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "email".to_string(),
                kind: "string".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "email_verified_at".to_string(),
                kind: "datetime | null".to_string(),
                required: false,
            },
            ReturnRow {
                attribute: "provider".to_string(),
                kind: "string | null".to_string(),
                required: false,
            },
            ReturnRow {
                attribute: "created_at".to_string(),
                kind: "datetime".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "updated_at".to_string(),
                kind: "datetime".to_string(),
                required: true,
            },
            ReturnRow {
                attribute: "roles".to_string(),
                kind: "array of { id, name }".to_string(),
                required: true,
            },
        ],
    }
}

fn parameters(values: impl IntoIterator<Item = Value>) -> Vec<DocsParameter> {
    values
        .into_iter()
        .map(|value| {
            let schema = parameter_schema(&value);
            DocsParameter {
                name: value.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                description: value
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                schema,
                location: value.get("in").and_then(Value::as_str).map(str::to_string),
            }
        })
        .collect()
}

fn parameter_schema(value: &Value) -> Option<String> {
    let schema = value.get("schema")?;
    let mut out = String::new();
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        out.push_str(kind);
    }
    for (label, key) in [("default", "default"), ("min", "minimum"), ("max", "maximum")] {
        if let Some(scalar) = schema.get(key) {
            if !out.is_empty() {
                out.push_str(" · ");
            }
            out.push_str(label);
            out.push(' ');
            match scalar {
                Value::String(text) => out.push_str(text),
                other => write!(out, "{other}").expect("BUG: fmt::Write for String is infallible"),
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn curl(method: &str, url: &str, bearer: bool, content_type: Option<&str>, body: Option<&str>) -> String {
    let mut lines = Vec::with_capacity(4);
    lines.push(format!("curl -X {method} {url}"));
    if bearer {
        lines.push("-H \"Authorization: Bearer {token}\"".to_string());
    }
    if let Some(content_type) = content_type {
        lines.push(format!("-H \"Content-Type: {content_type}\""));
    }
    if let Some(body) = body {
        lines.push(format!("-d {}", shell_single(body)));
    }
    lines.join(" \\\n  ")
}

fn shell_single(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[derive(Clone, Copy)]
enum AttributeSet {
    Response,
    Write,
    Patch,
}

fn list_document(resource: &ResourceDef) -> Value {
    json!({
        "data": [data_object(resource, true, AttributeSet::Response)],
        "meta": {
            "limit": query::DEFAULT_LIMIT,
            "offset": 0,
            "total": 1,
        }
    })
}

fn single_document(resource: &ResourceDef, with_id: bool, attributes: AttributeSet) -> Value {
    json!({ "data": data_object(resource, with_id, attributes) })
}

fn data_object(resource: &ResourceDef, with_id: bool, attributes: AttributeSet) -> Value {
    let mut data = Map::with_capacity(3);
    data.insert("type".into(), json!(resource.name));
    if with_id {
        data.insert("id".into(), json!(openapi::EXAMPLE_UUID));
    }
    data.insert("attributes".into(), Value::Object(attributes_of(resource, attributes)));
    Value::Object(data)
}

fn attributes_of(resource: &ResourceDef, set: AttributeSet) -> Map<String, Value> {
    let mut attributes = Map::new();

    match set {
        AttributeSet::Patch => {
            if let Some(field) = resource
                .fields
                .iter()
                .find(|field| field.required)
                .or_else(|| resource.fields.first())
            {
                attributes.insert(field.name.clone(), write_example(field));
            }
        }
        AttributeSet::Write => {
            for field in &resource.fields {
                if field.required || field.default_value.is_some() {
                    attributes.insert(field.name.clone(), write_example(field));
                }
            }
        }
        AttributeSet::Response => {
            for field in &resource.fields {
                attributes.insert(field.name.clone(), response_example(field));
            }
            attributes.insert("created_at".into(), json!(openapi::EXAMPLE_TIMESTAMP));
            attributes.insert("updated_at".into(), json!(openapi::EXAMPLE_TIMESTAMP));
        }
    }

    attributes
}

fn write_example(field: &FieldDef) -> Value {
    field
        .default_value
        .clone()
        .unwrap_or_else(|| openapi::attribute_example(field))
}

fn response_example(field: &FieldDef) -> Value {
    if field.sensitive {
        json!(MASK)
    } else {
        write_example(field)
    }
}

fn field_page(field: &FieldDef) -> DocsField {
    DocsField {
        name: field.name.clone(),
        kind: field.kind.as_str().to_string(),
        required: field.required,
        sensitive: field.sensitive,
        description: field_docs(field),
        enum_values: field.enum_values.clone(),
        relation_resource: relation_resource(field),
        searchable: field.searchable,
        writable: true,
    }
}

fn relation_resource(field: &FieldDef) -> Option<String> {
    field.relation.as_ref().map(|relation| relation.resource.clone())
}

fn list_filters(resource: &ResourceDef) -> Vec<DocsFilter> {
    let mut filters = Vec::with_capacity(resource.fields.len() + 3);
    for field in &resource.fields {
        let column = Column::Field(Arc::clone(field));
        filters.push(DocsFilter {
            field: field.name.clone(),
            kind: field.kind.as_str().to_string(),
            operators: advertised_operators(&column),
            sensitive: field.sensitive,
            enum_values: field.enum_values.clone(),
            relation_resource: relation_resource(field),
        });
    }
    for column in [SystemColumn::Id, SystemColumn::CreatedAt, SystemColumn::UpdatedAt] {
        filters.push(DocsFilter {
            field: column.name().to_string(),
            kind: match column {
                SystemColumn::Id => "uuid".to_string(),
                SystemColumn::CreatedAt | SystemColumn::UpdatedAt => "datetime".to_string(),
            },
            operators: advertised_operators(&Column::System(column)),
            sensitive: false,
            enum_values: Vec::new(),
            relation_resource: None,
        });
    }
    filters
}

fn advertised_operators(column: &Column) -> Vec<String> {
    Op::ALL
        .into_iter()
        .filter(|op| filter_advertised(column, *op))
        .map(|op| op.name().to_string())
        .collect()
}

fn filter_advertised(column: &Column, op: Op) -> bool {
    if let Column::Field(field) = column
        && field.sensitive
        && !matches!(op, Op::IsNull | Op::IsNotNull)
    {
        return false;
    }

    query::operator_allowed(column, op)
}

fn plain_docs_field(name: &str, kind: &str, required: bool, description: &str) -> DocsField {
    DocsField {
        name: name.to_string(),
        kind: kind.to_string(),
        required,
        sensitive: false,
        description: Some(description.to_string()),
        enum_values: Vec::new(),
        relation_resource: None,
        searchable: false,
        writable: false,
    }
}

fn read_kind(field: &DocsField) -> String {
    if field.sensitive {
        format!("\"{MASK}\" | {} | null", field.kind)
    } else {
        field.kind.clone()
    }
}

fn return_rows(resource: &ResourceDef, fields: &[DocsField]) -> Vec<ReturnRow> {
    let mut rows = Vec::with_capacity(fields.len() + 4);
    rows.push(ReturnRow {
        attribute: "id".to_string(),
        kind: "uuid".to_string(),
        required: true,
    });
    rows.push(ReturnRow {
        attribute: "type".to_string(),
        kind: format!("string (\"{}\")", resource.name),
        required: true,
    });
    for field in fields {
        rows.push(ReturnRow {
            attribute: format!("attributes.{}", field.name),
            kind: read_kind(field),
            required: field.required,
        });
    }
    rows.push(ReturnRow {
        attribute: "attributes.created_at".to_string(),
        kind: "datetime".to_string(),
        required: true,
    });
    rows.push(ReturnRow {
        attribute: "attributes.updated_at".to_string(),
        kind: "datetime".to_string(),
        required: true,
    });
    rows
}

fn field_docs(field: &FieldDef) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(description) = openapi::field_description(field) {
        parts.push(description);
    }
    let listed = parts.iter().any(|part| part.contains("One of "));
    let writable = openapi::writable_enum_values(field);
    if field.kind == FieldKind::Enum && !writable.is_empty() && !listed {
        parts.push(format!("One of {}.", writable.join(", ")));
    }
    if let Some(relation) = &field.relation {
        parts.push(format!(
            "Relates to {} ({}). The id must belong to a live related record.",
            relation.resource,
            relation.kind.as_str()
        ));
    }

    if parts.is_empty() { None } else { Some(parts.join("\n")) }
}

fn error_field(name: &str, kind: &str, required: bool, description: &str) -> DocsField {
    plain_docs_field(name, kind, required, description)
}

fn error_fields() -> Vec<DocsField> {
    vec![
        error_field(
            "errors",
            "array",
            true,
            "One or more error objects. The HTTP status is the status of the first.",
        ),
        error_field("errors[].status", "string", true, "HTTP status code, as a string."),
        error_field(
            "errors[].code",
            "string",
            true,
            "Machine-readable code for this failure.",
        ),
        error_field("errors[].title", "string", true, "Short title for the status."),
        error_field("errors[].detail", "string", true, "What went wrong."),
        error_field(
            "errors[].source.pointer",
            "string",
            false,
            "JSON pointer into the request body, when the failure is a field.",
        ),
        error_field(
            "errors[].source.parameter",
            "string",
            false,
            "Query parameter that failed, when the failure is in the query string.",
        ),
    ]
}

fn error_statuses(example_resource: Option<&ResourceDef>) -> Vec<ErrorStatus> {
    let conflict = example_resource.map_or_else(
        || "a posts record already holds that value for unique field(s) `slug`".to_string(),
        |resource| {
            let field = resource
                .fields
                .iter()
                .find(|field| field.unique)
                .map(|field| field.name.as_str())
                .unwrap_or("id");
            openapi::conflict_detail(&resource.name, field)
        },
    );

    vec![
        ErrorStatus {
            code: "400",
            title: "Bad Request",
            summary: "The body is not JSON, it is not a JSON:API document, or a query parameter is invalid. Codes: bad_request, invalid_json, invalid_query_param, field_not_sortable, field_not_searchable.",
            example: pretty(&json!({
                "errors": [{
                    "status": "400",
                    "code": "invalid_query_param",
                    "title": "Bad Request",
                    "detail": "`_limit` must be a whole number from 1 to 1000",
                    "source": { "parameter": "_limit" }
                }]
            })),
        },
        ErrorStatus {
            code: "401",
            title: "Unauthorized",
            summary: "The bearer token is missing, invalid, expired, or revoked. Issuing a token with the wrong email or password also returns 401. A wrong current password on `PUT /api/user/password` returns 422, not 401. Code: unauthenticated.",
            example: pretty(&json!({
                "errors": [{
                    "status": "401",
                    "code": "unauthenticated",
                    "title": "Unauthorized",
                    "detail": "send a credential as `Authorization: Bearer <token>`"
                }]
            })),
        },
        ErrorStatus {
            code: "403",
            title: "Forbidden",
            summary: "The caller's roles do not allow this action, a write touches a field those roles cannot set, or the resource is read-only. Code: forbidden. A field-level refusal includes source.pointer.",
            example: pretty(&json!({
                "errors": [{
                    "status": "403",
                    "code": "forbidden",
                    "title": "Forbidden",
                    "detail": "creating posts records is not allowed for your role"
                }]
            })),
        },
        ErrorStatus {
            code: "404",
            title: "Not Found",
            summary: "The resource does not exist, or no record has that id. Code: not_found.",
            example: pretty(&json!({
                "errors": [{
                    "status": "404",
                    "code": "not_found",
                    "title": "Not Found",
                    "detail": "No posts record matched that id"
                }]
            })),
        },
        ErrorStatus {
            code: "409",
            title: "Conflict",
            summary: "A unique field already holds that value (conflict), data.type does not match the resource (type_mismatch), or data.id does not match the id in the URL (conflict).",
            example: pretty(&json!({
                "errors": [{
                    "status": "409",
                    "code": "conflict",
                    "title": "Conflict",
                    "detail": conflict
                }]
            })),
        },
        ErrorStatus {
            code: "415",
            title: "Unsupported Media Type",
            summary: "POST, PUT, and PATCH `/v1/{resource}` require `Content-Type: application/vnd.api+json`. `/api` writes with a body require a JSON Content-Type. Code: unsupported_media_type.",
            example: pretty(&json!({
                "errors": [{
                    "status": "415",
                    "code": "unsupported_media_type",
                    "title": "Unsupported Media Type",
                    "detail": "writes require Content-Type: application/vnd.api+json"
                }]
            })),
        },
        ErrorStatus {
            code: "422",
            title: "Unprocessable Entity",
            summary: "A field value failed validation. One response can list several errors. Codes include required, unknown_field, invalid_type, and invalid_value. A wrong current password on `PUT /api/user/password` also returns 422. Each error points at the field with source.pointer.",
            example: pretty(&json!({
                "errors": [{
                    "status": "422",
                    "code": "required",
                    "title": "Unprocessable Entity",
                    "detail": "`title` is required",
                    "source": { "pointer": "/data/attributes/title" }
                }]
            })),
        },
        ErrorStatus {
            code: "429",
            title: "Too Many Requests",
            summary: "The caller exceeded the rate limit on token issue, signup, or a password change. Code: too_many_requests. Content-Type is `application/vnd.api+json`.",
            example: pretty(&json!({
                "errors": [{
                    "status": "429",
                    "code": "too_many_requests",
                    "title": "Too Many Requests",
                    "detail": "Too Many Attempts."
                }]
            })),
        },
    ]
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("BUG: example documents are json! values, so they serialize")
}
