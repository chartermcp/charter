pub struct NavLink {
    pub href: &'static str,
    pub label: &'static str,
    pub slug: &'static str,
}

pub struct NavGroup {
    pub label: &'static str,
    pub links: &'static [NavLink],
}

pub const NAV: &[NavGroup] = &[
    NavGroup {
        label: "Introduction",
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
                href: "/docs/quickstart/",
                label: "Quickstart",
                slug: "quickstart",
            },
        ],
    },
    NavGroup {
        label: "Concepts",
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
        label: "Interfaces",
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
                href: "/docs/cli/",
                label: "CLI",
                slug: "cli",
            },
        ],
    },
    NavGroup {
        label: "Reference",
        links: &[
            NavLink {
                href: "/docs/openapi/",
                label: "OpenAPI",
                slug: "openapi",
            },
            NavLink {
                href: "/docs/errors/",
                label: "Errors",
                slug: "errors",
            },
            NavLink {
                href: "/docs/environment-variables/",
                label: "Environment variables",
                slug: "environment-variables",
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
