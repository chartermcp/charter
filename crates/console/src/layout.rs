//! The console shell: a sidebar for signed-in pages, and a plain column for sign-in.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::icon::icon;
use topcoat::icon::iconify::iconify_icon;
use topcoat::router::error::redirect;
use topcoat::router::request::{headers, uri};
use topcoat::router::{Slot, layout};
use topcoat::view::{View, ViewExt, attributes, component, view};

use crate::components::breadcrumb::{
    breadcrumb, breadcrumb_item, breadcrumb_link, breadcrumb_list, breadcrumb_page,
    breadcrumb_separator,
};
use crate::components::button::{ButtonSize, ButtonVariant, button};
use crate::components::separator::{SeparatorOrientation, separator};
use crate::components::sidebar::{
    SidebarCollapsible, SidebarVariant, sidebar, sidebar_content, sidebar_footer, sidebar_group,
    sidebar_group_content, sidebar_group_label, sidebar_header, sidebar_inset, sidebar_menu,
    sidebar_menu_button, sidebar_menu_item, sidebar_provider,
};
use crate::state::ConsoleState;
use crate::ui::lift;

struct Crumb {
    label: String,
    href: Option<String>,
}

/// Which sidebar item is highlighted. Registry and record routes stay on Resources.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nav {
    Overview,
    Resources,
    Mcp,
    Import,
    Webhooks,
    Keys,
    Roles,
    Permissions,
    Users,
    Organizations,
    Audit,
    Logs,
    Settings,
    Other,
}

#[layout("/console")]
pub(crate) async fn console_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let display_name = state.display_name.clone();
    let version = state.version;
    let show_organizations = state.org_features.organizations;
    let path = uri(cx).path().trim_end_matches('/').to_owned();
    let guest = path == "/console/sign-in" || path == "/console/invitations/accept";
    let title = if display_name.is_empty() {
        "Console".to_owned()
    } else {
        format!("{display_name} Console")
    };
    let bits = usize::BITS.to_string();

    let viewer = state.host.viewer(headers(cx)).await.map_err(lift)?;
    if !guest && viewer.is_none() {
        return Err(redirect("/console/sign-in").into());
    }

    let email = viewer
        .as_ref()
        .map(|viewer| viewer.email.clone())
        .unwrap_or_default();
    let role = viewer.as_ref().and_then(|viewer| viewer.role.clone());

    let crumbs = breadcrumbs(&path);

    let brand = display_name.clone();
    if guest {
        Ok(guest_document(cx, title, bits, slot).boxed())
    } else {
        Ok(shell_document(
            cx,
            Shell {
                title,
                bits,
                brand,
                nav: active_nav(&path),
                crumbs,
                email,
                role,
                version,
                show_organizations,
            },
            slot,
        )
        .boxed())
    }
}

struct Shell {
    title: String,
    bits: String,
    brand: String,
    nav: Nav,
    crumbs: Vec<Crumb>,
    email: String,
    role: Option<String>,
    version: &'static str,
    show_organizations: bool,
}

fn resources_section(path: &str) -> bool {
    path == "/console/resources"
        || path.starts_with("/console/resources/")
        || path == "/console/registry"
        || path.starts_with("/console/registry/")
}

fn active_nav(path: &str) -> Nav {
    if path == "/console" {
        return Nav::Overview;
    }
    if resources_section(path) {
        return Nav::Resources;
    }
    if path == "/console/access/organizations" || path.starts_with("/console/access/organizations/")
    {
        return Nav::Organizations;
    }
    match path {
        "/console/mcp" => Nav::Mcp,
        "/console/import" => Nav::Import,
        "/console/webhooks" => Nav::Webhooks,
        "/console/access/api-keys" => Nav::Keys,
        "/console/access/roles" => Nav::Roles,
        "/console/access/permissions" => Nav::Permissions,
        "/console/access/users" => Nav::Users,
        "/console/monitor/audit" => Nav::Audit,
        "/console/monitor/logs" => Nav::Logs,
        "/console/configure/settings" => Nav::Settings,
        _ => Nav::Other,
    }
}

fn breadcrumbs(path: &str) -> Vec<Crumb> {
    let path = path.trim_end_matches('/');
    let overview = Crumb {
        label: "Overview".to_owned(),
        href: Some("/console".to_owned()),
    };

    if path == "/console" {
        return vec![Crumb {
            label: "Overview".to_owned(),
            href: None,
        }];
    }

    let mut crumbs = vec![overview];
    match path {
        "/console/resources" => crumbs.push(Crumb {
            label: "Resources".to_owned(),
            href: None,
        }),
        "/console/access/api-keys" => crumbs.push(Crumb {
            label: "API keys".to_owned(),
            href: None,
        }),
        "/console/access/permissions" => crumbs.push(Crumb {
            label: "Permissions".to_owned(),
            href: None,
        }),
        "/console/mcp" => crumbs.push(Crumb {
            label: "MCP".to_owned(),
            href: None,
        }),
        "/console/import" => crumbs.push(Crumb {
            label: "Import".to_owned(),
            href: None,
        }),
        "/console/webhooks" => crumbs.push(Crumb {
            label: "Webhooks".to_owned(),
            href: None,
        }),
        "/console/access/roles" => crumbs.push(Crumb {
            label: "Roles".to_owned(),
            href: None,
        }),
        "/console/access/users" => crumbs.push(Crumb {
            label: "Users".to_owned(),
            href: None,
        }),
        "/console/access/organizations" => crumbs.push(Crumb {
            label: "Organizations".to_owned(),
            href: None,
        }),
        "/console/monitor/audit" => crumbs.push(Crumb {
            label: "Audit".to_owned(),
            href: None,
        }),
        "/console/monitor/logs" => crumbs.push(Crumb {
            label: "Logs".to_owned(),
            href: None,
        }),
        "/console/configure/settings" => crumbs.push(Crumb {
            label: "Settings".to_owned(),
            href: None,
        }),
        "/console/registry/new" => {
            crumbs.push(Crumb {
                label: "Resources".to_owned(),
                href: Some("/console/resources".to_owned()),
            });
            crumbs.push(Crumb {
                label: "New resource".to_owned(),
                href: None,
            });
        }
        _ => {
            if let Some(rest) = path.strip_prefix("/console/access/organizations/") {
                if !rest.is_empty() && !rest.contains('/') {
                    crumbs.push(Crumb {
                        label: "Organizations".to_owned(),
                        href: Some("/console/access/organizations".to_owned()),
                    });
                    crumbs.push(Crumb {
                        label: rest.to_owned(),
                        href: None,
                    });
                }
            } else if let Some(rest) = path.strip_prefix("/console/registry/") {
                if !rest.is_empty() && !rest.contains('/') {
                    crumbs.push(Crumb {
                        label: "Resources".to_owned(),
                        href: Some("/console/resources".to_owned()),
                    });
                    crumbs.push(Crumb {
                        label: rest.to_owned(),
                        href: Some(format!("/console/resources/{rest}")),
                    });
                    crumbs.push(Crumb {
                        label: "Edit".to_owned(),
                        href: None,
                    });
                }
            } else if let Some(rest) = path.strip_prefix("/console/resources/") {
                push_record_crumbs(&mut crumbs, rest);
            }
        }
    }
    crumbs
}

fn push_record_crumbs(crumbs: &mut Vec<Crumb>, rest: &str) {
    crumbs.push(Crumb {
        label: "Resources".to_owned(),
        href: Some("/console/resources".to_owned()),
    });
    let mut parts = rest.split('/');
    let Some(name) = parts.next().filter(|name| !name.is_empty()) else {
        return;
    };
    let resource_href = format!("/console/resources/{name}");
    match parts.next() {
        None => crumbs.push(Crumb {
            label: name.to_owned(),
            href: None,
        }),
        Some("new") => {
            crumbs.push(Crumb {
                label: name.to_owned(),
                href: Some(resource_href),
            });
            crumbs.push(Crumb {
                label: "New".to_owned(),
                href: None,
            });
        }
        Some(id) => {
            crumbs.push(Crumb {
                label: name.to_owned(),
                href: Some(resource_href),
            });
            crumbs.push(Crumb {
                label: id.to_owned(),
                href: None,
            });
        }
    }
}

fn guest_document(cx: &Cx, title: String, bits: String, slot: Slot<'_>) -> impl View {
    view! { cx =>
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
                <meta name="theme-color" media="(prefers-color-scheme: light)" content="#f7f8fa">
                <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0f1720">
                <meta name="color-scheme" content="light dark">
                <title>(title)</title>
                <link rel="stylesheet" href="/console/assets/style.css">
                <script type="module" src="/console/assets/runtime.js" data-topcoat-usize-bits=(bits)></script>
            </head>
            <body class="bg-background text-foreground antialiased">
                <main class="mx-auto flex min-h-svh w-full max-w-md flex-col justify-center gap-6 px-6 py-16 pb-[max(4rem,env(safe-area-inset-bottom))]">
                    (slot)
                </main>
            </body>
        </html>
    }
}

fn shell_document(cx: &Cx, shell: Shell, slot: Slot<'_>) -> impl View {
    let Shell {
        title,
        bits,
        brand,
        nav,
        crumbs,
        email,
        role,
        version,
        show_organizations,
    } = shell;

    view! { cx =>
            <!DOCTYPE html>
            <html lang="en">
                <head>
                    <meta charset="utf-8">
                    <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
                    <meta name="theme-color" media="(prefers-color-scheme: light)" content="#f7f8fa">
                    <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0f1720">
                    <meta name="color-scheme" content="light dark">
                    <title>(title)</title>
                    <link rel="stylesheet" href="/console/assets/style.css">
                    <script type="module" src="/console/assets/runtime.js" data-topcoat-usize-bits=(bits)></script>
                </head>
                <body class="bg-background text-foreground antialiased">
                    sidebar_provider(
                        sidebar(
                            variant: SidebarVariant::Inset,
                            collapsible: SidebarCollapsible::None,
                            sidebar_header(
                                <a href="/console" class="flex items-center gap-2 px-2 text-sm font-semibold tracking-tight">
                                    <span class="inline-flex text-mark [&>svg]:size-4" aria-hidden="true">
                                        icon(data: iconify_icon!("lucide:zap"))
                                    </span>
                                    (brand)
                                </a>
                            )
                            sidebar_content(
                                manage_nav(nav: nav)
                                access_nav(nav: nav, show_organizations: show_organizations)
                                monitor_nav(nav: nav)
                                configure_nav(nav: nav)
                            )
                            sidebar_footer(
                                <div class="px-2 text-xs text-muted-foreground">
                                    ("v")(version)
                                </div>
                            )
                        )
                        sidebar_inset(
                            top_bar(crumbs: &crumbs, email: email.as_str(), role: role.as_deref())
                            <div class="mx-auto flex w-full max-w-6xl flex-col gap-6 px-6 py-6">
                                (slot)
                            </div>
                        )
                    )
                </body>
            </html>
    }
}

#[component]
async fn group_label(text: &'static str) -> Result<impl View> {
    Ok(view! {
        sidebar_group_label(
            attrs: attributes! { class="text-[11px] font-semibold uppercase tracking-wider" },
            (text)
        )
    })
}

#[component]
async fn manage_nav(nav: Nav) -> Result<impl View> {
    let overview = nav == Nav::Overview;
    let resources = nav == Nav::Resources;
    let mcp = nav == Nav::Mcp;
    let import = nav == Nav::Import;
    let webhooks = nav == Nav::Webhooks;
    Ok(view! {
        sidebar_group(
            group_label(text: "Manage")
            sidebar_group_content(
                sidebar_menu(
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console"),
                            active: overview,
                            icon(data: iconify_icon!("lucide:layout-dashboard"))
                            <span>"Overview"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/resources"),
                            active: resources,
                            icon(data: iconify_icon!("lucide:table"))
                            <span>"Resources"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/mcp"),
                            active: mcp,
                            icon(data: iconify_icon!("lucide:cable"))
                            <span>"MCP"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/import"),
                            active: import,
                            icon(data: iconify_icon!("lucide:upload"))
                            <span>"Import"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/webhooks"),
                            active: webhooks,
                            icon(data: iconify_icon!("lucide:webhook"))
                            <span>"Webhooks"</span>
                        )
                    )
                )
            )
        )
    })
}

#[component]
async fn access_nav(nav: Nav, show_organizations: bool) -> Result<impl View> {
    let keys = nav == Nav::Keys;
    let roles = nav == Nav::Roles;
    let permissions = nav == Nav::Permissions;
    let users = nav == Nav::Users;
    let organizations = nav == Nav::Organizations;
    Ok(view! {
        sidebar_group(
            group_label(text: "Access")
            sidebar_group_content(
                sidebar_menu(
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/access/api-keys"),
                            active: keys,
                            icon(data: iconify_icon!("lucide:key-round"))
                            <span>"API keys"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/access/roles"),
                            active: roles,
                            icon(data: iconify_icon!("lucide:badge"))
                            <span>"Roles"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/access/permissions"),
                            active: permissions,
                            icon(data: iconify_icon!("lucide:shield"))
                            <span>"Permissions"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/access/users"),
                            active: users,
                            icon(data: iconify_icon!("lucide:users"))
                            <span>"Users"</span>
                        )
                    )
                    if show_organizations {
                        sidebar_menu_item(
                            sidebar_menu_button(
                                href: Some("/console/access/organizations"),
                                active: organizations,
                                icon(data: iconify_icon!("lucide:building-2"))
                                <span>"Organizations"</span>
                            )
                        )
                    }
                )
            )
        )
    })
}

#[component]
async fn monitor_nav(nav: Nav) -> Result<impl View> {
    let audit = nav == Nav::Audit;
    let logs = nav == Nav::Logs;
    Ok(view! {
        sidebar_group(
            group_label(text: "Monitor")
            sidebar_group_content(
                sidebar_menu(
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/monitor/audit"),
                            active: audit,
                            icon(data: iconify_icon!("lucide:clipboard-list"))
                            <span>"Audit"</span>
                        )
                    )
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/monitor/logs"),
                            active: logs,
                            icon(data: iconify_icon!("lucide:scroll-text"))
                            <span>"Logs"</span>
                        )
                    )
                )
            )
        )
    })
}

#[component]
async fn configure_nav(nav: Nav) -> Result<impl View> {
    let settings = nav == Nav::Settings;
    Ok(view! {
        sidebar_group(
            group_label(text: "Configure")
            sidebar_group_content(
                sidebar_menu(
                    sidebar_menu_item(
                        sidebar_menu_button(
                            href: Some("/console/configure/settings"),
                            active: settings,
                            icon(data: iconify_icon!("lucide:settings"))
                            <span>"Settings"</span>
                        )
                    )
                )
            )
        )
    })
}

#[component]
async fn top_bar(crumbs: &[Crumb], email: &str, role: Option<&str>) -> Result<impl View> {
    Ok(view! {
        sidebar_header(
            <div class="flex w-full items-center gap-3">
                breadcrumb(
                    breadcrumb_list(
                        for (index, crumb) in crumbs.iter().enumerate() {
                            if index > 0 {
                                breadcrumb_separator()
                            }
                            breadcrumb_item(
                                if let Some(href) = crumb.href.as_deref() {
                                    breadcrumb_link(
                                        attrs: attributes! { href=(href) },
                                        (crumb.label.as_str())
                                    )
                                } else {
                                    breadcrumb_page((crumb.label.as_str()))
                                }
                            )
                        }
                    )
                )
                <span class="flex-1"></span>
                <div class="hidden text-right text-xs text-muted-foreground sm:block">
                    <div>(email)</div>
                    if let Some(role) = role {
                        <div>(role)</div>
                    }
                </div>
                separator(orientation: SeparatorOrientation::Vertical)
                <form method="post" action="/console/sign-out">
                    button(
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        attrs: attributes! { type="submit" },
                        "Sign out"
                    )
                </form>
            </div>
        )
    })
}
