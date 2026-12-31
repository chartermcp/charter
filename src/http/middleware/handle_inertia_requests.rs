use laravel::config::app::Environment;
use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::{AccessToken, Resource, Role, User};
use crate::support::auth_gates;
use crate::support::license::{self, LicenseReport};

pub struct HandleInertiaRequests;

#[derive(Serialize)]
struct SharedUser {
    id: laravel::str::Uuid,
    name: String,
    email: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedConsoleResource {
    name: String,
    read_only: bool,
    enabled: bool,
}

#[derive(Serialize)]
struct SharedConsoleCounts {
    resources: usize,
    roles: u64,
    users: u64,
    tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedLicense {
    status: license::LicenseStatus,
    nag: bool,
    message: Option<String>,
    host: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedConsole {
    environment: String,
    admin_role: String,
    user_role: String,
    docs_enabled: bool,
    reveal_secrets: bool,
    resources: Vec<SharedConsoleResource>,
    counts: SharedConsoleCounts,
    license: SharedLicense,
}

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let charter = auth_gates::charter();
        // INTENTIONAL: anonymous docs have no session, so they share no signed-in user.
        let has_session = request.session().is_ok();
        laravel::view::share("has_session", has_session);
        let user: Option<User> = if has_session { request.user().await? } else { None };
        let shared_user = user.as_ref().map(|user| SharedUser {
            id: user.id,
            name: user.name.clone(),
            email: user.email.clone(),
        });

        let console_user = user.filter(|_| request.path().starts_with("/console"));
        let host = request.host();
        let console = inertia::lazy(async move || -> laravel::Result<Option<SharedConsole>> {
            let Some(user) = console_user else {
                return Ok(None);
            };
            let charter = auth_gates::charter();
            let roles = user.live_roles_once().await?;
            if !roles.iter().any(|role| role.name == charter.admin_role) {
                return Ok(None);
            }

            load_console_props(&charter, &host).await.map(Some)
        });

        Ok(props! {
            name => laravel::config().app.name.clone(),
            // INTENTIONAL: public docs have no session, so there is no flash status to share.
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            auth => props! {
                user => shared_user,
                authMode => charter.auth_mode()?.as_str(),
                allowSignup => charter.allows_signup() && charter.allows_password_auth()?,
                ssoProviders => if charter.allows_sso()? {
                    auth_gates::configured_sso_providers()
                } else {
                    Vec::<&str>::new()
                },
            },
            console => console,
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

async fn load_console_props(charter: &crate::config::charter::Charter, host: &str) -> laravel::Result<SharedConsole> {
    let (live_resources, roles_count, users_count, tokens_count) = tokio::try_join!(
        Resource::all_live(),
        Role::query().filter(Role::deleted_at.is_null()).count(),
        User::query().count(),
        AccessToken::query().filter(AccessToken::active()).count(),
    )?;

    let resources = live_resources
        .into_iter()
        .map(|resource| SharedConsoleResource {
            name: resource.name,
            read_only: resource.read_only,
            enabled: resource.enabled,
        })
        .collect::<Vec<_>>();

    let environment = match &laravel::config().app.env {
        Environment::Production => String::from("prod"),
        Environment::Staging => String::from("staging"),
        Environment::Local => String::from("local"),
        Environment::Testing => String::from("test"),
        other => other.to_string(),
    };

    Ok(SharedConsole {
        environment,
        admin_role: charter.admin_role.clone(),
        user_role: charter.admin_role.clone(),
        docs_enabled: !charter.disable_docs,
        reveal_secrets: charter.reveal_secrets,
        counts: SharedConsoleCounts {
            resources: resources.len(),
            roles: roles_count,
            users: users_count,
            tokens: tokens_count,
        },
        resources,
        license: shared_license(license::cached_report_for_host(host).await),
    })
}

fn shared_license(report: LicenseReport) -> SharedLicense {
    SharedLicense {
        status: report.status,
        nag: report.nag,
        message: report.message,
        host: report.host,
    }
}
