#[derive(clap::Args, Debug)]
/// Import a server configuration
pub(crate) struct ImportArgs {}

impl ImportArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        let _database_url = match std::env::var("DATABASE_URL") {
            Ok(database_url) => database_url,
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "DATABASE_URL not set",
                ));
            }
        };

        todo!("implement")
    }
}
