use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Charter {
    /// Run pending migrations when the application boots.
    #[env("CHARTER_AUTO_MIGRATE", default = true)]
    pub auto_migrate: bool,

    /// 32-byte hex key signing access tokens. Falls back to a key derived from `APP_KEY`.
    #[env("CHARTER_TOKEN_KEY")]
    pub token_key: Option<String>,

    /// Lifetime of newly issued access tokens, in seconds.
    #[env("CHARTER_TOKEN_TTL", default = 2_592_000)]
    pub token_ttl: i64,

    /// How long a validated token stays in the cache before it is re-checked, in seconds.
    #[env("CHARTER_TOKEN_CACHE_TTL", default = 300)]
    pub token_cache_ttl: i64,

    /// How long this process trusts its snapshot of resources, fields and permissions, in seconds.
    #[env("CHARTER_REGISTRY_TTL", default = 30)]
    pub registry_ttl: i64,

    /// Hide `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog`.
    #[env("CHARTER_DISABLE_OPENAPI", default = false)]
    pub disable_openapi: bool,

    /// Absolute origin for the OpenAPI server URL and API catalog links.
    /// Falls back to the request origin when unset.
    #[env("CHARTER_BASE_URL")]
    pub base_url: Option<String>,

    /// Holders of this role also get the registry tools over HTTP MCP, besides their record tools.
    #[env("CHARTER_MCP_ADMIN_ROLE", default = "admin")]
    pub mcp_admin_role: String,
}
