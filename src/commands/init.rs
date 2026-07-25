#[derive(clap::Args, Debug)]
/// Initialize the database and create the schema
pub(crate) struct InitArgs {}

impl InitArgs {
    // sync entrypoint: dispatch stays uniform across subcommands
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

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

            db::ensure_schema(&pool, &[ledger::STATEMENTS])
                .await
                .map_err(std::io::Error::other)?;

            println!("Database schema initialized");

            Ok(())
        })
    }
}
