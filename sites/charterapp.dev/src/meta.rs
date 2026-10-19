//! Per-route title + description for layout `<head>` / OG tags.

pub struct PageMeta {
    pub title: &'static str,
    pub description: &'static str,
}

/// Meta for paths that match no page.
pub const NOT_FOUND: PageMeta = PageMeta {
    title: "Page not found — Charter",
    description: "This page does not exist.",
};

/// `None` when no page serves `path`.
pub fn meta_for_path(path: &str) -> Option<PageMeta> {
    let path = path.trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };

    let meta = match path {
        "/" => PageMeta {
            title: "Charter — An API runtime built for MCP",
            description: "One config file, one binary. Agents and people call the same API, over MCP or REST, with OpenAPI, docs and llms.txt generated for you.",
        },
        "/changelog" => PageMeta {
            title: "Changelog — Charter",
            description: "Charter releases and their notes.",
        },
        "/docs" | "/docs/why-charter" => PageMeta {
            title: "Why Charter — Charter docs",
            description: "Why Charter: an API runtime built for MCP.",
        },
        "/docs/install" => PageMeta {
            title: "Install — Charter docs",
            description: "Install Charter with the install script, Homebrew or the container image.",
        },
        "/docs/quickstart" => PageMeta {
            title: "Quickstart — Charter docs",
            description: "Set up Charter, run it locally and make your first request.",
        },
        "/docs/config-file" => PageMeta {
            title: "Config file — Charter docs",
            description: "The Charter config file. Import and export resources, fields, permissions and webhooks as TOML or YAML.",
        },
        "/docs/resources" => PageMeta {
            title: "Resources — Charter docs",
            description: "Charter resources, fields, relations, validation and system columns.",
        },
        "/docs/roles-and-permissions" => PageMeta {
            title: "Roles and permissions — Charter docs",
            description: "Roles, three-layer permissions, and how to authenticate API calls in Charter.",
        },
        "/docs/mcp" => PageMeta {
            title: "MCP — Charter docs",
            description: "Run Charter as an MCP server and see the tools it offers.",
        },
        "/docs/rest-api" => PageMeta {
            title: "REST API — Charter docs",
            description: "Charter's JSON:API REST surface, query filters, pagination and soft delete.",
        },
        "/docs/cli" => PageMeta {
            title: "CLI — Charter docs",
            description: "Every Charter CLI command, with its global flags.",
        },
        "/docs/openapi" => PageMeta {
            title: "OpenAPI — Charter docs",
            description: "Where Charter serves OpenAPI 3.1 and how to include registry paths.",
        },
        "/docs/webhooks" => PageMeta {
            title: "Webhooks — Charter docs",
            description: "Charter webhook subscriptions, event names, payloads and delivery headers.",
        },
        "/docs/errors" => PageMeta {
            title: "Errors — Charter docs",
            description: "Charter error shapes on REST, the CLI and MCP.",
        },
        "/docs/environment-variables" => PageMeta {
            title: "Environment variables — Charter docs",
            description: "Environment variables Charter reads at runtime.",
        },
        "/docs/docker" => PageMeta {
            title: "Deploy with Docker — Charter docs",
            description: "Run Charter and Postgres with Docker Compose.",
        },
        "/docs/install-on-ubuntu" => PageMeta {
            title: "Install on Ubuntu — Charter docs",
            description: "Install and run Charter on an Ubuntu server with systemd.",
        },
        "/docs/mutual-tls-cloudflare" | "/docs/vps-setup" => PageMeta {
            title: "Mutual TLS with Cloudflare — Charter docs",
            description: "Configure mutual TLS between Cloudflare and Charter with Authenticated Origin Pulls.",
        },
        "/docs/digitalocean-app-platform" => PageMeta {
            title: "DigitalOcean App Platform — Charter docs",
            description: "Deploy Charter on DigitalOcean App Platform with a managed Postgres database.",
        },
        _ => return None,
    };
    Some(meta)
}

pub fn docs_slug(path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches('/');
    match path {
        "/docs" | "/docs/why-charter" => Some("why-charter"),
        "/docs/install" => Some("install"),
        "/docs/quickstart" => Some("quickstart"),
        "/docs/config-file" => Some("config-file"),
        "/docs/resources" => Some("resources"),
        "/docs/roles-and-permissions" => Some("roles-and-permissions"),
        "/docs/mcp" => Some("mcp"),
        "/docs/rest-api" => Some("rest-api"),
        "/docs/cli" => Some("cli"),
        "/docs/openapi" => Some("openapi"),
        "/docs/webhooks" => Some("webhooks"),
        "/docs/errors" => Some("errors"),
        "/docs/environment-variables" => Some("environment-variables"),
        "/docs/docker" => Some("docker"),
        "/docs/install-on-ubuntu" => Some("install-on-ubuntu"),
        "/docs/mutual-tls-cloudflare" | "/docs/vps-setup" => Some("mutual-tls-cloudflare"),
        "/docs/digitalocean-app-platform" => Some("digitalocean-app-platform"),
        _ => None,
    }
}
