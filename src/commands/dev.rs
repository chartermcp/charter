use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

#[derive(clap::Args, Debug)]
/// Start the server in development mode with all options enabled
pub(crate) struct DevArgs {
    /// Bind address
    #[arg(long, value_name = "HOST", default_value = "0.0.0.0")]
    host: IpAddr,

    /// Port
    #[arg(short, long, value_name = "PORT", default_value_t = 3000)]
    port: u16,
}

impl DevArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(database_url) => database_url,
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "DATABASE_URL not set",
                ));
            }
        };

        let server_url = format!("http://localhost:{}", self.port);

        eprint!(
            "  Charter v0.1.0 (dev)
    ✓ REST      {}/v1
    ✓ OpenAPI   {}/openapi.json
    ✓ Docs      {}/docs
    ✓ MCP       {}/mcp
    ✓ Console   {}/console",
            server_url, server_url, server_url, server_url, server_url,
        );

        Server::new(
            SocketAddr::new(self.host, self.port),
            db::ConnectOptions::new(database_url),
            Some(4),
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: true,
                openapi_enabled: true,
                metadata_enabled: true,
                mcp_enabled: true,
            },
        )
        .run()
    }
}
