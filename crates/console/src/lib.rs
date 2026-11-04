//! Server-rendered admin console.
//!
//! Serves a console under `/console`. Pages call a [`ConsoleHost`] the server
//! implements, so a signed-in user can do only what their role allows. See
//! [`disabled_from_env`].

// `#[component]`, `#[page]`, and `#[layout]` derive `Props` with a `builder`
// method that shares its name with a trait method. The generated item is not
// ours to rename.
#![allow(clippy::same_name_method)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod audit;
mod components;
mod home;
mod host;
mod import;
mod invitations;
mod keys;
mod layout;
mod logs;
mod mcp;
mod organizations;
mod page_chrome;
mod permissions;
mod records;
mod resources;
mod roles;
mod schema;
mod settings;
mod sign_in;
mod state;
mod ui;
mod users;
mod webhooks;

use std::sync::Arc;

use axum::Router;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use topcoat::router::tower::TowerService;
use topcoat::runtime::RouterBuilderRuntimeExt;

pub use host::{
    ApiKeyItem, AuditItem, Choice, Column, ConsoleError, ConsoleHost, CreatedKey, FieldFlags,
    FieldIssue, FieldSettings, FormField, ImportRun, InputKind, McpPage, McpTool, NamedId,
    NewField, NewResource, OrgDetail, OrgFeatures, OrgInvitationItem, OrgItem, OrgMemberItem,
    OrgSsoDraft, OrgSsoItem, PermissionDraft, PermissionItem, PermissionsPage, RecordForm,
    RecordList, RecordRow, ResourceSettings, ResourceSummary, RoleItem, SchemaField,
    SchemaResource, SessionUpdate, SettingItem, UserItem, Viewer, WebhookItem, disables,
};
use state::ConsoleState;

/// Build the console router. Owns its full `/console/...` paths so the
/// composition root can `.merge` it alongside the API router.
///
/// `version` is shown in the header — pass the binary's `CARGO_PKG_VERSION`.
///
/// Styles and the Topcoat runtime are embedded in the binary and served from
/// `/console/assets`. There is no asset directory beside the executable.
pub fn router(
    host: Arc<dyn ConsoleHost>,
    display_name: String,
    version: &'static str,
    org_features: OrgFeatures,
) -> Router {
    let topcoat = topcoat::router::Router::builder()
        .app_context(ConsoleState {
            host,
            display_name,
            version,
            org_features,
        })
        .layout(layout::console_layout)
        .page(sign_in::sign_in_page)
        .page(home::home_page)
        .page(resources::resources_page)
        .page(records::list_page)
        .page(records::new_page)
        .page(records::edit_page)
        .page(schema::new_page)
        .page(schema::edit_page)
        .page(keys::keys_page)
        .page(mcp::mcp_page)
        .page(import::import_page)
        .page(webhooks::webhooks_page)
        .page(roles::roles_page)
        .page(permissions::permissions_page)
        .page(users::users_page)
        .page(organizations::organizations_page)
        .page(organizations::organization_page)
        .page(organizations::organizations_submit)
        .page(organizations::organization_submit)
        .page(invitations::accept_page)
        .page(invitations::accept_submit)
        .page(audit::audit_page)
        .page(logs::logs_page)
        .page(settings::settings_page)
        .page(sign_in::sign_in_submit)
        .route(sign_in::sign_out_submit)
        .page(records::create_submit)
        .page(records::save_submit)
        .page(records::delete_submit)
        .page(schema::create_submit)
        .page(schema::edit_submit)
        .page(keys::keys_submit)
        .page(permissions::permissions_submit)
        .runtime()
        .build();
    let service = TowerService::new(topcoat);
    Router::new()
        .route("/console/assets/style.css", get(style_css))
        .route("/console/assets/runtime.js", get(runtime_js))
        .route("/console/assets/geist.woff2", get(geist_woff2))
        .route_service("/console", service.clone())
        .route_service("/console/{*path}", service)
}

/// Whether `CHARTER_DISABLE_CONSOLE` asks for the console to be left unmounted.
/// Accepts `1`, `true`, `on`, or `yes`.
#[must_use]
pub fn disabled_from_env() -> bool {
    disables(std::env::var("CHARTER_DISABLE_CONSOLE").ok().as_deref())
}

/// `GET /console/assets/style.css` — the theme compiled into the binary.
async fn style_css() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/css; charset=utf-8"),
        )],
        include_str!(concat!(env!("OUT_DIR"), "/tailwind.css")),
    )
}

/// `GET /console/assets/geist.woff2` — variable Geist, embedded with the binary.
async fn geist_woff2() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("font/woff2"),
        )],
        include_bytes!("../fonts/Geist-Variable.woff2").as_slice(),
    )
}

/// `GET /console/assets/runtime.js` — the Topcoat browser runtime, embedded so
/// the release image stays a single binary.
#[allow(clippy::large_include_file)]
async fn runtime_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/javascript; charset=utf-8"),
        )],
        include_str!("../assets/runtime.js"),
    )
}
