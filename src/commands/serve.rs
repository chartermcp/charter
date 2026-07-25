use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

// One bool per `--no-*` opt-out flag; grouping them into an enum would only
// obscure the clap derive.
#[allow(clippy::struct_excessive_bools)]
#[derive(clap::Args, Debug)]
/// Launch the server in production mode
pub(crate) struct ServeArgs {
    /// Bind address
    #[arg(long, value_name = "HOST", default_value = "0.0.0.0")]
    host: IpAddr,

    /// Port
    #[arg(short, long, value_name = "PORT", default_value_t = 3000)]
    port: u16,

    /// Database URL
    #[arg(long = "db", value_name = "URL", env = "DATABASE_URL")]
    database_url: String,

    /// Maximum pooled database connections
    #[arg(
        long,
        value_name = "N",
        env = "DATABASE_MAX_CONNECTIONS",
        default_value_t = db::DEFAULT_MAX_CONNECTIONS,
    )]
    max_connections: u32,

    #[arg(long, env = "CHARTER_HTTP_WORKERS")]
    workers: Option<usize>,

    /// Disable the docs page
    #[arg(long)]
    no_docs: bool,

    /// Disable the OpenAPI document endpoints
    #[arg(long)]
    no_openapi: bool,

    /// Disable the /v1/metadata registry endpoints
    #[arg(long)]
    no_metadata: bool,

    /// Disable the /mcp MCP server endpoint
    #[arg(long)]
    no_mcp: bool,
}

impl ServeArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        Server::new(
            SocketAddr::new(self.host, self.port),
            db::ConnectOptions::new(self.database_url.clone())
                .with_max_connections(self.max_connections),
            self.workers,
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: !self.no_docs,
                openapi_enabled: !self.no_openapi,
                metadata_enabled: !self.no_metadata,
                mcp_enabled: !self.no_mcp,
            },
        )
        .run()
    }
}
