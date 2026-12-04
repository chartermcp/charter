pub struct NavLink {
    pub href: &'static str,
    pub label: &'static str,
    pub slug: &'static str,
}

pub struct NavGroup {
    /// Heading shown above the links; `None` for the opening group.
    pub label: Option<&'static str>,
    pub links: &'static [NavLink],
}

pub const NAV: &[NavGroup] = &[
    NavGroup {
        label: None,
        links: &[
            NavLink {
                href: "/docs/",
                label: "Why Charter",
                slug: "why-charter",
            },
            NavLink {
                href: "/docs/install/",
                label: "Install",
                slug: "install",
            },
            NavLink {
                href: "/docs/requirements/",
                label: "Requirements",
                slug: "requirements",
            },
            NavLink {
                href: "/docs/quickstart/",
                label: "Quickstart",
                slug: "quickstart",
            },
        ],
    },
    NavGroup {
        label: Some("Define"),
        links: &[
            NavLink {
                href: "/docs/config-file/",
                label: "Config file",
                slug: "config-file",
            },
            NavLink {
                href: "/docs/resources/",
                label: "Resources",
                slug: "resources",
            },
            NavLink {
                href: "/docs/roles-and-permissions/",
                label: "Roles and permissions",
                slug: "roles-and-permissions",
            },
        ],
    },
    NavGroup {
        label: Some("Connect"),
        links: &[
            NavLink {
                href: "/docs/mcp/",
                label: "MCP",
                slug: "mcp",
            },
            NavLink {
                href: "/docs/rest-api/",
                label: "REST API",
                slug: "rest-api",
            },
            NavLink {
                href: "/docs/openapi/",
                label: "OpenAPI",
                slug: "openapi",
            },
            NavLink {
                href: "/docs/realtime/",
                label: "Realtime",
                slug: "realtime",
            },
            NavLink {
                href: "/docs/webhooks/",
                label: "Webhooks",
                slug: "webhooks",
            },
        ],
    },
    NavGroup {
        label: Some("Manage"),
        links: &[
            NavLink {
                href: "/docs/cli/",
                label: "CLI",
                slug: "cli",
            },
            NavLink {
                href: "/docs/organizations/",
                label: "Organizations",
                slug: "organizations",
            },
            NavLink {
                href: "/docs/invitations/",
                label: "Invitations",
                slug: "invitations",
            },
            NavLink {
                href: "/docs/sso/",
                label: "SSO",
                slug: "sso",
            },
        ],
    },
    NavGroup {
        label: Some("Guides"),
        links: &[
            NavLink {
                href: "/docs/opentelemetry/",
                label: "OpenTelemetry",
                slug: "opentelemetry",
            },
            NavLink {
                href: "/docs/docker/",
                label: "Deploy with Docker",
                slug: "docker",
            },
            NavLink {
                href: "/docs/install-on-ubuntu/",
                label: "Install on Ubuntu",
                slug: "install-on-ubuntu",
            },
            NavLink {
                href: "/docs/mutual-tls-cloudflare/",
                label: "Mutual TLS with Cloudflare",
                slug: "mutual-tls-cloudflare",
            },
            NavLink {
                href: "/docs/digitalocean-app-platform/",
                label: "DigitalOcean App Platform",
                slug: "digitalocean-app-platform",
            },
        ],
    },
    NavGroup {
        label: Some("Reference"),
        links: &[
            NavLink {
                href: "/docs/environment-variables/",
                label: "Environment variables",
                slug: "environment-variables",
            },
            NavLink {
                href: "/docs/mail/",
                label: "Mail",
                slug: "mail",
            },
            NavLink {
                href: "/docs/errors/",
                label: "Errors",
                slug: "errors",
            },
        ],
    },
];

/// Label for the active docs page, used by the mobile nav summary.
pub fn label_for_slug(slug: &str) -> &'static str {
    for group in NAV {
        for link in group.links {
            if link.slug == slug {
                return link.label;
            }
        }
    }
    "Docs"
}
