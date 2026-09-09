use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use db::auth::{Accounts, ApiKeys, CreateAccount, CreateApiKey, CreateUser, Users};
use server::{Server, ServerOptions, password, tokens};

/// Email of the operator seeded on a first run.
const DEV_ADMIN_EMAIL: &str = "dev@local.host";

/// Example invocations shown at the end of `charter dev --help`.
const EXAMPLES: &str = "\
Examples:
  charter dev
  charter dev --port 8080
  charter dev --host 0.0.0.0   # container workflows only";

/// Refusal message when `APP_ENV` names a production environment.
const PRODUCTION_REFUSAL: &str = "\
`charter dev` seeds an operator with a printed password and API key, and is \
not safe to run in production; APP_ENV says this is production";

/// Refusal message when the target database already has control-plane
/// admins, the signal a fresh dev database doesn't have.
const EXISTING_ADMINS_REFUSAL: &str = "\
this database already has control-plane admins, which usually means it's a \
real deployment rather than a fresh dev database";

/// Run the API server in development mode
///
/// The same server as `charter serve`, preconfigured for local work: every
/// surface is enabled, the worker count is fixed, and the URLs are printed on
/// startup.
///
/// Unlike `charter serve`, this seeds a control-plane operator on a fresh
/// database and prints their password and API key, so the registry is reachable
/// without any further setup. It refuses to run when APP_ENV is production, and
/// separately refuses when the database already has control-plane admins (a
/// signal a fresh dev database doesn't have), unless
/// --dangerously-allow-existing-admins is passed.
///
/// The database comes from DATABASE_URL, read from the environment or ./.env.
/// Use `charter serve` when you need to size the connection pool or the worker
/// threads from the environment, or to turn surfaces off.
// clap prints these doc comments as help text, so no backticks.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct DevArgs {
    // Unlike `charter serve`, defaults to loopback-only: `dev` prints a
    // working operator credential, so it must not sail onto every interface
    // just because APP_ENV was left unset. Override for the
    // container/docker-compose workflow, which does need 0.0.0.0.
    /// Bind address
    #[arg(
        long,
        value_name = "HOST",
        env = "CHARTER_HOST",
        default_value = "127.0.0.1"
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

    /// Start even if the target database already has control-plane admins
    ///
    /// A real deployment has admins; a fresh dev database does not, so this
    /// is treated as a production signal independent of APP_ENV and refused
    /// by default. Only pass this if you know the database is safe to seed a
    /// printed dev credential into.
    #[arg(long)]
    dangerously_allow_existing_admins: bool,
}

impl DevArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Catches running the wrong subcommand on a real host.
        if server::is_production() {
            return Err(crate::CliError::new(
                crate::Code::RuntimeProductionRefused,
                PRODUCTION_REFUSAL,
            )
            .with_step("Use `charter serve`, then `charter admin create` for an operator."));
        }

        let database_url = crate::settings::database_url()?;

        // Before the banner, so the credentials print with the startup output.
        let seeded = bootstrap_dev_admin(&database_url, self.dangerously_allow_existing_admins)?;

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

        if let Some(seeded) = &seeded {
            // Shown once. Only hashes are kept, so neither can be recovered —
            // use `charter admin create` for another.
            use std::fmt::Write as _;
            // Writing to a `String` can't fail.
            let _ = write!(
                banner,
                "\n  Seeded a control-plane admin (shown once):\n\
                 \x20   email     {DEV_ADMIN_EMAIL}\n\
                 \x20   password  {password}\n\
                 \x20   api key   {key}\n\n\
                 \x20 curl -H \"authorization: Bearer {key}\" \\\n\
                 \x20      {server_url}/v1/metadata/resources\n\n",
                password = seeded.password,
                key = seeded.api_key,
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
            },
        )
        .run()?;

        Ok(())
    }
}

/// Decide whether `charter dev` should refuse to start because the database
/// already has control-plane admins, kept separate from the database lookup
/// so the decision itself is unit-testable without Postgres.
const fn admins_refusal(
    has_existing_admins: bool,
    allow_existing_admins: bool,
) -> Option<&'static str> {
    if has_existing_admins && !allow_existing_admins {
        Some(EXISTING_ADMINS_REFUSAL)
    } else {
        None
    }
}

/// The credentials `bootstrap_dev_admin` minted, printed once in the banner.
struct SeededAdmin {
    password: String,
    api_key: String,
}

/// Create a first operator if the database has none, returning the credentials
/// generated for them. Returns `None` if any admin already exists and
/// `allow_existing_admins` overrides the refusal; errors if it doesn't.
///
/// Both secrets are random every time: a fixed one in an open-source project is
/// a credential every reader already has.
fn bootstrap_dev_admin(
    database_url: &str,
    allow_existing_admins: bool,
) -> crate::Result<Option<SeededAdmin>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let options = db::ConnectOptions::new(database_url.to_owned());
        let pool = db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

        // The server does this too, but seeding needs the tables now.
        db::ensure_schema(&pool, &[ledger::STATEMENTS])
            .await
            .map_err(crate::CliError::from)?;

        let db: Arc<dyn db::Database> = Arc::new(db::Postgres::new(pool));
        let users = Users::new(Arc::clone(&db));

        let has_existing_admins = users.any_admins().await.map_err(crate::CliError::from)?;
        if let Some(reason) = admins_refusal(has_existing_admins, allow_existing_admins) {
            return Err(
                crate::CliError::new(crate::Code::RuntimeProductionRefused, reason)
                    .with_detail("`charter dev` seeds an operator and prints their credentials.")
                    .with_step("Use `charter serve` against a real deployment.")
                    .with_step("Or pass --dangerously-allow-existing-admins to start anyway."),
            );
        }
        if has_existing_admins {
            return Ok(None);
        }

        let password = tokens::random_api_key("");
        let password_hash = password::hash(&password)
            .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))?;

        let user = users
            .create(CreateUser {
                name: "Dev Admin".to_owned(),
                email: DEV_ADMIN_EMAIL.to_owned(),
                email_verified: Some(true),
                image: None,
                role: Some("admin".to_owned()),
            })
            .await
            .map_err(crate::CliError::from)?;

        // Their own creation time, so this needs no clock of its own.
        users
            .set_admin_since(user.id, Some(user.created_at))
            .await
            .map_err(crate::CliError::from)?;

        Accounts::new(Arc::clone(&db))
            .create(CreateAccount {
                user_id: user.id,
                account_id: user.id.to_string(),
                provider_id: "credential".to_owned(),
                password: Some(password_hash),
                access_token: None,
                refresh_token: None,
                id_token: None,
                access_token_expires_at: None,
                refresh_token_expires_at: None,
                scope: None,
            })
            .await
            .map_err(crate::CliError::from)?;

        let api_key = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        ApiKeys::new(db)
            .create(CreateApiKey {
                user_id: user.id,
                name: Some("Dev key".to_owned()),
                token_prefix: tokens::key_prefix_hint(&api_key, 6),
                token_hash: tokens::hash_api_key(&api_key),
                expires_at: None,
            })
            .await
            .map_err(crate::CliError::from)?;

        Ok(Some(SeededAdmin { password, api_key }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_derive_is_well_formed() {
        <DevArgs as clap::Args>::augment_args(clap::Command::new("dev")).debug_assert();
    }

    #[test]
    fn default_host_is_loopback_only() {
        let matches = <DevArgs as clap::Args>::augment_args(clap::Command::new("dev"))
            .try_get_matches_from(["dev"])
            .expect("no required args");
        let host: &IpAddr = matches.get_one("host").expect("host has a default");
        assert_eq!(*host, IpAddr::from([127, 0, 0, 1]));
    }

    #[test]
    fn refuses_when_admins_exist_and_override_not_passed() {
        assert_eq!(admins_refusal(true, false), Some(EXISTING_ADMINS_REFUSAL));
    }

    #[test]
    fn allows_existing_admins_with_the_override_flag() {
        assert_eq!(admins_refusal(true, true), None);
    }

    #[test]
    fn allows_a_fresh_database_with_no_admins() {
        assert_eq!(admins_refusal(false, false), None);
        assert_eq!(admins_refusal(false, true), None);
    }
}
