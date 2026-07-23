use server::{Server, ServerOptions};
use std::net::SocketAddr;

#[derive(clap::Args, Debug)]
/// Start the Charter server
pub(crate) struct ServeArgs {
    #[arg(long, env = "SNAAPI_ADDR", default_value = "127.0.0.1:3000")]
    addr: SocketAddr,

    #[arg(long, env = "SNAAPI_HTTP_WORKERS")]
    workers: Option<usize>,

    /// Disable the docs page
    #[arg(long)]
    no_docs: bool,

    /// Disable the OpenAPI document endpoints (/openapi.json, /openapi.yaml)
    #[arg(long)]
    no_openapi: bool,
}

impl ServeArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        Server::new(
            self.addr,
            self.workers,
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: !self.no_docs,
                openapi_enabled: !self.no_openapi,
            },
        )
        .run()
    }
}
