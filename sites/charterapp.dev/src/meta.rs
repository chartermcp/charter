//! Per-route title + description for layout `<head>` / OG tags.

pub struct PageMeta {
    pub title: &'static str,
    pub description: &'static str,
    /// When set, layout emits `<meta name="robots" content=…>`.
    pub robots: Option<&'static str>,
}

const fn page(title: &'static str, description: &'static str) -> PageMeta {
    PageMeta {
        title,
        description,
        robots: None,
    }
}

/// Meta for paths that match no page.
pub const NOT_FOUND: PageMeta = PageMeta {
    title: "Page not found — Charter",
    description: "This page does not exist.",
    robots: Some("noindex"),
};

/// `None` when no page serves `path`.
pub fn meta_for_path(path: &str) -> Option<PageMeta> {
    let path = path.trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };

    let meta = match path {
        "/" => page(
            "Charter — The API runtime built for MCP",
            "Shape the API once. MCP, REST, docs, OpenAPI, and OpenTelemetry come with the runtime.",
        ),
        "/changelog" => page("Changelog — Charter", "Charter releases and their notes."),
        "/pricing" => PageMeta {
            title: "Pricing — Charter",
            description: "Charter plans: Free and Pro. No public list prices yet.",
            robots: Some("noindex, nofollow"),
        },
        "/docs" | "/docs/why-charter" => page(
            "Why Charter — Charter docs",
            "The API runtime built for MCP. Deploy it, then apply a config file. Operators and end-user agents each get an MCP server.",
        ),
        "/docs/install" => page(
            "Install — Charter docs",
            "Install Charter with the install script, Homebrew or the container image.",
        ),
        "/docs/requirements" => page(
            "Requirements — Charter docs",
            "Postgres, DATABASE_URL, and the database role privileges Charter needs to run.",
        ),
        "/docs/quickstart" => page(
            "Quickstart — Charter docs",
            "Start a local Charter project from a Compose file, connect an agent, and commit charter.toml.",
        ),
        "/docs/config-file" => page(
            "Config file — Charter docs",
            "The Charter config file. Import and export resources, fields, permissions and webhooks as TOML.",
        ),
        "/docs/resources" => page(
            "Resources — Charter docs",
            "Charter resources, fields, relations, validation and system columns.",
        ),
        "/docs/roles-and-permissions" => page(
            "Roles and permissions — Charter docs",
            "Roles, three-layer permissions, and how to authenticate API calls in Charter.",
        ),
        "/docs/mcp" => page(
            "MCP — Charter docs",
            "Operators use Admin MCP. End-user agents use Resource MCP, under the same roles as REST.",
        ),
        "/docs/rest-api" => page(
            "REST API — Charter docs",
            "Charter's JSON:API REST surface, query filters, pagination and soft delete.",
        ),
        "/docs/cli" => page(
            "CLI — Charter docs",
            "Every Charter CLI command, with its global flags.",
        ),
        "/docs/organizations" => page(
            "Organizations — Charter docs",
            "Platform organizations and membership on the Pro binary.",
        ),
        "/docs/invitations" => page(
            "Invitations — Charter docs",
            "Invite people to a Pro organization by email.",
        ),
        "/docs/sso" => page(
            "SSO — Charter docs",
            "Organization-scoped OpenID Connect single sign-on on Pro.",
        ),
        "/docs/mail" => page(
            "Mail — Charter docs",
            "Outbound email settings for invitations (SMTP or log).",
        ),
        "/docs/openapi" => page(
            "OpenAPI — Charter docs",
            "Where Charter serves OpenAPI 3.1 and how to include registry paths.",
        ),
        "/docs/realtime" => page(
            "Realtime — Charter docs",
            "Charter Server-Sent Events on resource GETs, Accept negotiation, snapshot and lifecycle events.",
        ),
        "/docs/webhooks" => page(
            "Webhooks — Charter docs",
            "Charter webhook subscriptions, event names, payloads and delivery headers.",
        ),
        "/docs/errors" => page(
            "Errors — Charter docs",
            "Charter error shapes on REST, the CLI and MCP.",
        ),
        "/docs/environment-variables" => page(
            "Environment variables — Charter docs",
            "Environment variables Charter reads at runtime.",
        ),
        "/docs/opentelemetry" => page(
            "OpenTelemetry — Charter docs",
            "Export Charter traces, metrics, and logs to an OTLP endpoint.",
        ),
        "/docs/docker" => page(
            "Deploy with Docker — Charter docs",
            "Run Charter and Postgres with Docker Compose.",
        ),
        "/docs/install-on-ubuntu" => page(
            "Install on Ubuntu — Charter docs",
            "Install and run Charter on an Ubuntu server with systemd.",
        ),
        "/docs/mutual-tls-cloudflare" | "/docs/vps-setup" => page(
            "Mutual TLS with Cloudflare — Charter docs",
            "Configure mutual TLS between Cloudflare and Charter with Authenticated Origin Pulls.",
        ),
        "/docs/digitalocean-app-platform" => page(
            "DigitalOcean App Platform — Charter docs",
            "Deploy Charter on DigitalOcean App Platform with a managed Postgres database.",
        ),
        _ => return None,
    };
    Some(meta)
}

pub fn docs_slug(path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches('/');
    match path {
        "/docs" | "/docs/why-charter" => Some("why-charter"),
        "/docs/install" => Some("install"),
        "/docs/requirements" => Some("requirements"),
        "/docs/quickstart" => Some("quickstart"),
        "/docs/config-file" => Some("config-file"),
        "/docs/resources" => Some("resources"),
        "/docs/roles-and-permissions" => Some("roles-and-permissions"),
        "/docs/mcp" => Some("mcp"),
        "/docs/rest-api" => Some("rest-api"),
        "/docs/cli" => Some("cli"),
        "/docs/organizations" => Some("organizations"),
        "/docs/invitations" => Some("invitations"),
        "/docs/sso" => Some("sso"),
        "/docs/openapi" => Some("openapi"),
        "/docs/realtime" => Some("realtime"),
        "/docs/webhooks" => Some("webhooks"),
        "/docs/errors" => Some("errors"),
        "/docs/environment-variables" => Some("environment-variables"),
        "/docs/mail" => Some("mail"),
        "/docs/opentelemetry" => Some("opentelemetry"),
        "/docs/docker" => Some("docker"),
        "/docs/install-on-ubuntu" => Some("install-on-ubuntu"),
        "/docs/mutual-tls-cloudflare" | "/docs/vps-setup" => Some("mutual-tls-cloudflare"),
        "/docs/digitalocean-app-platform" => Some("digitalocean-app-platform"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::meta_for_path;

    #[test]
    fn pricing_is_hidden_from_search() {
        let meta = meta_for_path("/pricing/").expect("pricing meta");
        assert_eq!(meta.title, "Pricing — Charter");
        assert_eq!(meta.robots, Some("noindex, nofollow"));
    }
}
