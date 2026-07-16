use server::Server;
use std::net::SocketAddr;

#[derive(clap::Args, Debug)]
/// Run the HTTP server
pub struct ServeArgs {
    #[arg(long, env = "SNAAPI_ADDR", default_value = "127.0.0.1:3000")]
    addr: SocketAddr,

    #[arg(long, env = "SNAAPI_HTTP_WORKERS")]
    workers: Option<usize>,
}

impl ServeArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
    pub fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        Server::new(self.addr, self.workers).run()
    }
}
