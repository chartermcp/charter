use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use db::auth::{Admins, CreateAdmin};
use oidc::DevIssuer;
use server::{Server, ServerOptions, password, tokens};

/// Audience the dev issuer mints for.
const ADMIN_AUDIENCE: &str = "charter-control-plane";

/// Email of the operator seeded on a first run.
const DEV_ADMIN_EMAIL: &str = "dev@local.host";

/// Example invocations shown at the end of `charter dev --help`.
const EXAMPLES: &str = "\
Examples:
  charter dev
  charter dev --port 8080";

/// Run the API server in development mode
///
/// The same server as `charter serve`, preconfigured for local work: every
/// surface is enabled, the worker count is fixed, and the URLs are printed on
/// startup.
///
/// Unlike `charter serve`, this enables an in-process token issuer so operators
/// can sign in to the control plane with an email and password instead of
/// standing up an identity provider. That issuer's keys are generated fresh on
/// every start and are never written anywhere, so tokens do not survive a
/// restart. It refuses to run when APP_ENV is production.
///
/// The database comes from DATABASE_URL, read from the environment or ./.env.
/// Use `charter serve` when you need to size the connection pool or the worker
/// threads from the environment, or to turn surfaces off.
// clap prints these doc comments as help text, so no backticks.
#[allow(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct DevArgs {
    // Shared with `charter serve` on purpose; don't rename per subcommand.
    /// Bind address
    #[arg(
        long,
        value_name = "HOST",
        env = "CHARTER_HOST",
        default_value = "0.0.0.0"
    )]
    host: IpAddr,

    /// Port
    #[arg(
        short,
        long,
        value_name = "PORT",
        env = "CHARTER_PORT",
        default_value_t = 3000
    )]
    port: u16,
}

impl DevArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> std::io::Result<()> {
        // Catches running the wrong subcommand on a real host. `serve.rs`
        // simply has no code that can build a `DevIssuer`.
        if is_production() {
            return Err(std::io::Error::other(
                "`charter dev` enables an email/password login for the control plane \
                 and is not safe to run in production. APP_ENV says this is production; \
                 use `charter serve` with OIDC_ISSUER_URL configured instead.",
            ));
        }

        let database_url = crate::settings::database_url()?;

        // Kept in memory only, so a restart invalidates every token it issued.
        let dev_issuer = Arc::new(
            DevIssuer::generate(ADMIN_AUDIENCE)
                .map_err(|err| std::io::Error::other(err.to_string()))?,
        );

        // Before the banner, so the password prints with the startup output.
        let seeded = bootstrap_dev_admin(&database_url)?;

        let server_url = format!("http://localhost:{}", self.port);

        let mut banner = format!(
            "  Charter v{version} (dev)\n\
             \x20   ✓ REST      {server_url}/v1\n\
             \x20   ✓ OpenAPI   {server_url}/openapi.json\n\
             \x20   ✓ Docs      {server_url}/docs\n\
             \x20   ✓ MCP       {server_url}/mcp\n\
             \x20   ✓ Worker    queues: {queues}\n",
            version = env!("CARGO_PKG_VERSION"),
            queues = server::jobs::QUEUES.join(", "),
        );

        if let Some(password) = &seeded {
            // Shown once. Only the hash is kept, so it can't be recovered —
            // use `charter admin create` for another.
            use std::fmt::Write as _;
            // Writing to a `String` can't fail.
            let _ = write!(
                banner,
                "\n  Seeded a control-plane admin (shown once):\n\
                 \x20   email     {DEV_ADMIN_EMAIL}\n\
                 \x20   password  {password}\n\
                 \x20   token     POST {server_url}/api/admin/dev-token\n\n"
            );
        }
        crate::output::banner(&banner)?;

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
                // Everything on: a fresh database just works, and webhooks and
                // imports fire without a second terminal running `charter work`.
                schema_init_enabled: true,
                worker_enabled: true,
                worker_concurrency: server::DEFAULT_WORKER_CONCURRENCY,
                telemetry: ctx.telemetry(),
                dev_issuer: Some(dev_issuer),
            },
        )
        .run()
    }
}

/// Whether `APP_ENV` says this is production, read the same way `AuthConfig`
/// reads it.
fn is_production() -> bool {
    matches!(
        std::env::var("APP_ENV").as_deref(),
        Ok("production" | "prod")
    )
}

/// Create a first operator if the database has none, returning the password
/// generated for them. Returns `None` if any admin already exists.
///
/// The password is random every time: a fixed one in an open-source project is
/// a credential every reader already has, and `charter dev` binds `0.0.0.0`.
fn bootstrap_dev_admin(database_url: &str) -> std::io::Result<Option<String>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let options = db::ConnectOptions::new(database_url.to_owned());
        let pool = db::connect(&options).await.map_err(std::io::Error::other)?;

        // The server does this too, but seeding needs the tables now.
        db::ensure_schema(&pool, &[ledger::STATEMENTS])
            .await
            .map_err(std::io::Error::other)?;

        let db: Arc<dyn db::Database> = Arc::new(db::Postgres::new(pool));
        let admins = Admins::new(db);

        if admins.any_exist().await.map_err(std::io::Error::other)? {
            return Ok(None);
        }

        let password = tokens::random_api_key("");
        let password_hash =
            password::hash(&password).map_err(|err| std::io::Error::other(err.to_string()))?;

        admins
            .create(CreateAdmin {
                name: "Dev Admin".to_owned(),
                email: DEV_ADMIN_EMAIL.to_owned(),
                password_hash: Some(password_hash),
            })
            .await
            .map_err(std::io::Error::other)?;

        Ok(Some(password))
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    #[test]
    fn the_derive_is_well_formed() {
        <DevArgs as clap::Args>::augment_args(clap::Command::new("dev")).debug_assert();
    }
}
