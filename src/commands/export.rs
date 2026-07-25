use server::{Server, ServerOptions};
use std::net::{IpAddr, SocketAddr};

#[derive(clap::Args, Debug)]
/// Export the server configuration
pub(crate) struct ExportArgs {}

impl ExportArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        // require DATABASE_URL
        let database_url = std::env::var("DATABASE_URL");
        if database_url.is_err() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "DATABASE_URL not set",
            ));
        }

        todo!()
    }
}
