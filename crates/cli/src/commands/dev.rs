use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use kernel::db::auth::{
    Accounts, ApiKeys, CreateAccount, CreateApiKey, CreateUser, UserRow, Users,
};
use server::{Server, ServerOptions, password, tokens};
use uuid::Uuid;

/// Email of the operator seeded on a first run.
const DEV_ADMIN_EMAIL: &str = "dev@local.host";

/// Example invocations shown at the end of `charter dev --help`.
const EXAMPLES: &str = "\
Examples:
  charter dev
  charter dev --port 8080
  charter dev --host 0.0.0.0   # container workflows; needs COOKIE_SIGNING_KEY
  charter dev --reseed   # rotate the dev admin's password and API key
  charter dev --no-watch
  charter dev --config ./api.toml";

/// Refusal message when `APP_ENV` names a production environment.
const PRODUCTION_REFUSAL: &str = "\
`charter dev` seeds an operator with a printed password and API key, and is \
not safe to run in production; APP_ENV says this is production";

/// Refusal message when `dev` is asked to bind an address other machines can
/// reach without its own signing key.
const PUBLIC_BIND_REFUSAL: &str = "\
`charter dev` uses the development cookie signing key, which is published in \
Charter's source, so on an address other machines can reach anyone who reads \
it can forge a session cookie for any user";

/// Refusal message when the target database has control-plane admins other
/// than the dev admin, the signal a fresh dev database doesn't have.
const EXISTING_ADMINS_REFUSAL: &str = "\
this database has control-plane admins other than dev@local.host, which \
usually means it's a real deployment rather than a dev database";

/// Run the API server in development mode
///
/// The same server as `charter serve`, preconfigured for local work: every
/// surface is enabled, the worker count is fixed, and the URLs are printed on
/// startup.
///
/// Unlike `charter serve`, this seeds a control-plane operator on a fresh
/// database and prints their password and API key, so the registry is reachable
/// without any further setup. Running it again against the same database
/// leaves that operator alone; pass --reseed to rotate their password and API
/// key instead. It refuses to run when APP_ENV is production, and separately
/// refuses when the database has control-plane admins other than the dev
/// admin (a signal a fresh dev database doesn't have), unless --force is
/// passed. Binding anything but a loopback address needs COOKIE_SIGNING_KEY
/// set, since the built-in development key is published in Charter's source.
///
/// By default the registry file (charter.toml, or --config) stays in step
/// with the database. A resource, field, permission, or webhook added from
/// the CLI, the HTTP API, or MCP is written into the file, and saving the
/// file applies it to the database. Removing a resource from the file drops
/// that resource's data table. Pass --no-watch to leave the file alone.
///
/// The database comes from DATABASE_URL when set; otherwise a Compose
/// Postgres URL is derived from CHARTER_API_NAME (or the project slug) and
/// `docker compose up -d postgres` is run when needed. Use `charter serve`
/// when you need to size the connection pool or the worker threads from the
/// environment, or to turn surfaces off.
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

    /// Start even if the database has control-plane admins other than
    /// dev@local.host
    ///
    /// A real deployment has other admins; a fresh dev database does not, so
    /// this is treated as a production signal independent of APP_ENV and
    /// refused by default. Starting this way does not seed dev@local.host;
    /// combine with --reseed to seed it into that database anyway.
    #[arg(long)]
    force: bool,

    /// Rotate the dev admin's credentials
    ///
    /// Sets a new password on dev@local.host and mints a fresh API key,
    /// printing both. Earlier keys keep working. On a fresh database this is
    /// the same as the default first-run seeding.
    #[arg(long)]
    reseed: bool,

    /// Registry file kept in step with the database
    #[arg(
        long,
        value_name = "PATH",
        env = "CHARTER_CONFIG_PATH",
        default_value = "charter.toml"
    )]
    config: PathBuf,

    /// Do not mirror the registry file and the database
    #[arg(
        long,
        env = "CHARTER_NO_WATCH",
        value_parser = crate::flags::truthy,
        default_value_t = false
    )]
    no_watch: bool,
}

impl DevArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Catches running the wrong subcommand on a real host.
        if server::RuntimeProfile::from_env(self.host.is_loopback()).is_production() {
            return Err(crate::CliError::new(
                crate::Code::RuntimeProductionRefused,
                PRODUCTION_REFUSAL,
            )
            .with_step("Use `charter serve`, then `charter admin create` for an operator."));
        }

        if let Err(refusal) = public_bind_allowed(self.host, |key| std::env::var(key).ok()) {
            return Err(crate::CliError::new(crate::Code::ConfigInvalidEnv, refusal)
                .with_step("Set COOKIE_SIGNING_KEY (generate one with `openssl rand -base64 64`).")
                .with_step("Or drop --host / CHARTER_HOST and stay on 127.0.0.1."));
        }

        let resolved = super::dev_db::resolve_database_url()?;
        super::dev_db::ensure_local_postgres(&resolved.url, resolved.source)?;
        let database_url = resolved.url;

        // Before the banner, so the credentials print with the startup output.
        let outcome = bootstrap_dev_admin(&database_url, self.reseed, self.force)?;

        let server_url = format!("http://{}:{}", url_host(self.host), self.port);
        let paid = super::license::paid_features(
            console_disabled(),
            server::organizations_disabled_from_env(),
            server::invitations_disabled_from_env(),
            server::sso_disabled_from_env(),
        )?;
        let mut banner = surface_banner(&server_url, paid.console);

        match outcome {
            DevAdminOutcome::Seeded(creds) => {
                banner.push_str(&credentials_block(
                    "Seeded a control-plane admin (shown once):",
                    &creds,
                    &server_url,
                ));
            }
            DevAdminOutcome::Rotated(creds) => {
                banner.push_str(&credentials_block(
                    "Rotated the dev admin's credentials (shown once):",
                    &creds,
                    &server_url,
                ));
            }
            DevAdminOutcome::Existing => {
                use std::fmt::Write as _;
                // Writing to a `String` can't fail.
                let _ = write!(
                    banner,
                    "\n  Control-plane admin {DEV_ADMIN_EMAIL} already exists; credentials \
                     were shown on first run.\n  Pass --reseed to rotate them.\n\n"
                );
            }
            DevAdminOutcome::Skipped => {
                use std::fmt::Write as _;
                // Writing to a `String` can't fail.
                let _ = write!(
                    banner,
                    "\n  Started without seeding a dev admin (--force). Pass --reseed to seed \
                     {DEV_ADMIN_EMAIL}.\n\n"
                );
            }
        }
        crate::output::banner(&banner)?;

        let watch = if self.no_watch {
            None
        } else {
            Some(super::dev_watch::start(
                self.config.clone(),
                database_url.clone(),
                ctx.telemetry(),
            )?)
        };

        Server::new(
            SocketAddr::new(self.host, self.port),
            kernel::db::ConnectOptions::new(database_url),
            Some(4),
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: true,
                openapi_enabled: true,
                llms_enabled: true,
                registry_enabled: true,
                mcp_enabled: true,
                // Everything on: a fresh database just works, and webhooks and
                // imports fire without a second terminal running `charter work`.
                schema_init_enabled: true,
                worker_enabled: true,
                worker_concurrency: server::DEFAULT_WORKER_CONCURRENCY,
                telemetry: ctx.telemetry(),
                // This subcommand exists only for local work, so it says so
                // outright rather than making the operator set APP_ENV to get
                // the built-in dev signing key.
                app_env: server::AppEnv::Development,
                tls: None,
                health_addr: None,
                console_enabled: paid.console,
                organizations_enabled: paid.organizations,
                invitations_enabled: paid.invitations,
                sso_enabled: paid.sso,
                // Dev seeds its own operator. The one-time setup page stays off.
                setup_token_hash: None,
                ..ServerOptions::default()
            }
            .apply_env_opt_outs(),
        )
        .run()?;

        drop(watch);
        Ok(())
    }
}

/// Refuse a non-loopback bind unless the operator brought a signing key of
/// their own. Pure so it's unit-testable without mutating process env, which the
/// test suite can't safely do (tests run in parallel).
fn public_bind_allowed(
    host: IpAddr,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<(), &'static str> {
    if host.is_loopback() {
        return Ok(());
    }
    match lookup("COOKIE_SIGNING_KEY") {
        Some(key) if !key.trim().is_empty() => Ok(()),
        Some(_) | None => Err(PUBLIC_BIND_REFUSAL),
    }
}

/// What `bootstrap_dev_admin` decided to do, once the database calls that
/// feed it (dev-admin lookup, foreign-admin check) are pure booleans.
#[derive(Debug, PartialEq, Eq)]
enum DevAdminAction {
    /// Fresh database, or `--force --reseed` against one with foreign admins.
    Seed,
    /// The dev admin exists and `--reseed` was passed.
    Rotate,
    /// The dev admin exists; nothing to do.
    KeepExisting,
    /// `--force` alone against foreign admins: start, don't seed.
    SkipSeeding,
}

/// Decide what `charter dev` should do about the dev admin, kept separate
/// from the database lookups so the decision itself is unit-testable without
/// Postgres.
// Four independent flags, each meaningful on its own; a two-variant enum per
// pair would just move the same booleans one level up.
#[expect(clippy::fn_params_excessive_bools)]
const fn dev_admin_action(
    dev_admin_exists: bool,
    foreign_admins_exist: bool,
    reseed: bool,
    force: bool,
) -> Result<DevAdminAction, &'static str> {
    if dev_admin_exists && reseed {
        Ok(DevAdminAction::Rotate)
    } else if dev_admin_exists {
        Ok(DevAdminAction::KeepExisting)
    } else if foreign_admins_exist && !force {
        Err(EXISTING_ADMINS_REFUSAL)
    } else if foreign_admins_exist && !reseed {
        Ok(DevAdminAction::SkipSeeding)
    } else {
        Ok(DevAdminAction::Seed)
    }
}

/// The credentials `bootstrap_dev_admin` minted, printed once in the banner.
struct SeededAdmin {
    password: String,
    api_key: String,
}

/// What `bootstrap_dev_admin` did to the database.
enum DevAdminOutcome {
    /// Fresh admin created; first-run banner.
    Seeded(SeededAdmin),
    /// `--reseed` rotated an existing dev admin's credentials.
    Rotated(SeededAdmin),
    /// The dev admin already existed and nothing changed.
    Existing,
    /// `--force` started without seeding.
    Skipped,
}

/// Bootstrap or rotate the dev admin per [`dev_admin_action`], returning what
/// happened so `DevArgs::run` can print the right banner.
///
/// Both secrets minted along the way are random every time: a fixed one in an
/// open-source project is a credential every reader already has.
fn bootstrap_dev_admin(
    database_url: &str,
    reseed: bool,
    force: bool,
) -> crate::Result<DevAdminOutcome> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let options = kernel::db::ConnectOptions::new(database_url.to_owned());
        let pool = kernel::db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;

        // The server does this too, but seeding needs the tables now.
        kernel::db::migrate(&pool).await.map_err(crate::CliError::from)?;

        let db = kernel::db::database_for_pool(&pool, otel::noop());
        let users = Users::new(Arc::clone(&db));

        let dev_user = users
            .find_by_email(DEV_ADMIN_EMAIL)
            .await
            .map_err(crate::CliError::from)?;
        let foreign_admins_exist = users
            .list_admins()
            .await
            .map_err(crate::CliError::from)?
            .iter()
            .any(|u| !u.email.eq_ignore_ascii_case(DEV_ADMIN_EMAIL));

        let action = dev_admin_action(dev_user.is_some(), foreign_admins_exist, reseed, force)
            .map_err(|reason| {
                crate::CliError::new(crate::Code::RuntimeProductionRefused, reason)
                    .with_detail(
                        "`charter dev` seeds an operator and prints their credentials.",
                    )
                    .with_step("Use `charter serve` against a real deployment.")
                    .with_step(
                        "Or pass --force to start anyway (add --reseed to also seed dev@local.host).",
                    )
            })?;

        match action {
            DevAdminAction::Seed => {
                let seeded = seed_dev_admin(&db, &users).await?;
                Ok(DevAdminOutcome::Seeded(seeded))
            }
            DevAdminAction::Rotate => {
                let Some(user) = dev_user else {
                    return Err(crate::CliError::new(
                        crate::Code::RuntimeInternal,
                        "dev admin disappeared between lookup and rotate",
                    ));
                };
                let rotated = rotate_dev_admin(&db, &users, &user).await?;
                Ok(DevAdminOutcome::Rotated(rotated))
            }
            DevAdminAction::KeepExisting => Ok(DevAdminOutcome::Existing),
            DevAdminAction::SkipSeeding => Ok(DevAdminOutcome::Skipped),
        }
    })
}

/// Create `dev@local.host` on a database with no such user yet.
async fn seed_dev_admin(
    db: &Arc<dyn kernel::db::Database>,
    users: &Users,
) -> crate::Result<SeededAdmin> {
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

    let password = tokens::random_api_key("");
    let password_hash = password::hash(&password)
        .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))?;

    Accounts::new(Arc::clone(db))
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

    let api_key = mint_dev_api_key(db, user.id).await?;

    Ok(SeededAdmin { password, api_key })
}

/// Rotate an existing dev admin's password and mint a fresh API key. Nothing
/// is deleted: older keys and the account row (if one already exists) stay
/// valid alongside the new ones.
async fn rotate_dev_admin(
    db: &Arc<dyn kernel::db::Database>,
    users: &Users,
    user: &UserRow,
) -> crate::Result<SeededAdmin> {
    let password = tokens::random_api_key("");
    let password_hash = password::hash(&password)
        .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))?;

    let accounts = Accounts::new(Arc::clone(db));
    let updated = accounts
        .update_password(user.id, &password_hash)
        .await
        .map_err(crate::CliError::from)?;

    // No credential row to update (e.g. the user was created some other
    // way): create one instead of silently doing nothing.
    if !updated {
        accounts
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
    }

    if user.admin_since.is_none() {
        users
            .set_admin_since(user.id, Some(user.created_at))
            .await
            .map_err(crate::CliError::from)?;
    }

    let api_key = mint_dev_api_key(db, user.id).await?;

    Ok(SeededAdmin { password, api_key })
}

/// Mint and store a fresh "Dev key" API key for `user_id`, returning the raw
/// key (only the hash is kept, so this is the only time it's visible).
async fn mint_dev_api_key(
    db: &Arc<dyn kernel::db::Database>,
    user_id: Uuid,
) -> crate::Result<String> {
    let api_key = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
    ApiKeys::new(Arc::clone(db))
        .create(CreateApiKey {
            user_id,
            name: Some("Dev key".to_owned()),
            token_prefix: tokens::key_prefix_hint(&api_key, 6),
            token_hash: tokens::hash_api_key(&api_key),
            expires_at: None,
        })
        .await
        .map_err(crate::CliError::from)?;
    Ok(api_key)
}

/// Render the "here are the credentials, shown once" block shared by the
/// seed and rotate banners.
fn credentials_block(heading: &str, creds: &SeededAdmin, server_url: &str) -> String {
    format!(
        "\n  {heading}\n\
         \x20   email     {DEV_ADMIN_EMAIL}\n\
         \x20   password  {password}\n\
         \x20   api key   {key}\n\n\
         \x20 curl -H \"authorization: Bearer {key}\" \\\n\
         \x20      {server_url}/registry/resources\n\n",
        password = creds.password,
        key = creds.api_key,
    )
}

/// Host part of the banner URLs. Loopback and wildcard binds print as `localhost`
/// so the URLs stay clickable.
fn url_host(host: IpAddr) -> String {
    if host.is_loopback() || host.is_unspecified() {
        "localhost".to_owned()
    } else if let IpAddr::V6(v6) = host {
        format!("[{v6}]")
    } else {
        host.to_string()
    }
}

/// Startup lines for the local surfaces. `console` adds the `/console` URL.
fn surface_banner(server_url: &str, console: bool) -> String {
    use std::fmt::Write as _;
    let mut banner = format!(
        "  Charter v{version} (dev)\n\
         \x20   ✓ REST      {server_url}/v1\n\
         \x20   ✓ OpenAPI   {server_url}/openapi.json\n\
         \x20   ✓ Docs      {server_url}/docs\n",
        version = env!("CARGO_PKG_VERSION"),
    );
    if console {
        let _ = writeln!(banner, "    ✓ Console   {server_url}/console");
    }
    let queues = server::jobs::QUEUES.join(", ");
    let _ = writeln!(banner, "    ✓ LLMs      {server_url}/llms.txt");
    let _ = writeln!(banner, "    ✓ MCP       {server_url}/mcp");
    let _ = writeln!(banner, "    ✓ MCP API   {server_url}/v1/mcp");
    let _ = writeln!(banner, "    ✓ Worker    queues: {queues}");
    banner
}

fn console_disabled() -> bool {
    server::console_disabled_from_env()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_prints_the_console_when_asked() {
        let banner = surface_banner("http://localhost:3000", true);
        assert!(banner.contains("✓ Console   http://localhost:3000/console"));
    }

    #[test]
    fn banner_omits_the_console_when_not_asked() {
        let banner = surface_banner("http://localhost:3000", false);
        assert!(!banner.contains("/console"));
    }

    #[test]
    fn banner_lists_admin_and_resource_mcp() {
        let banner = surface_banner("http://localhost:3000", false);
        assert!(banner.contains("✓ MCP       http://localhost:3000/mcp"));
        assert!(banner.contains("✓ MCP API   http://localhost:3000/v1/mcp"));
    }

    #[test]
    fn banner_host_is_localhost_for_loopback_and_wildcard_binds() {
        assert_eq!(url_host(IpAddr::from([127, 0, 0, 1])), "localhost");
        assert_eq!(url_host(IpAddr::from([0, 0, 0, 0])), "localhost");
        assert_eq!(url_host(IpAddr::from([0u16; 8])), "localhost");
    }

    #[test]
    fn banner_host_shows_a_specific_bind_address() {
        assert_eq!(url_host(IpAddr::from([192, 168, 1, 20])), "192.168.1.20");
        assert_eq!(
            url_host(IpAddr::from([0xfd00, 0, 0, 0, 0, 0, 0, 1])),
            "[fd00::1]"
        );
    }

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

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + use<'a> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn a_loopback_bind_needs_no_signing_key() {
        for host in ["127.0.0.1", "::1"] {
            let host: IpAddr = host.parse().expect("valid address");
            assert_eq!(public_bind_allowed(host, env(&[])), Ok(()));
        }
    }

    #[test]
    fn a_public_bind_without_a_signing_key_is_refused() {
        for host in ["0.0.0.0", "192.168.1.10", "::"] {
            let host: IpAddr = host.parse().expect("valid address");
            assert_eq!(
                public_bind_allowed(host, env(&[])),
                Err(PUBLIC_BIND_REFUSAL),
                "{host}"
            );
            assert_eq!(
                public_bind_allowed(host, env(&[("COOKIE_SIGNING_KEY", "  ")])),
                Err(PUBLIC_BIND_REFUSAL),
                "{host}: an empty value is not a key"
            );
        }
    }

    #[test]
    fn a_public_bind_with_a_signing_key_is_allowed() {
        let host: IpAddr = "0.0.0.0".parse().expect("valid address");
        assert_eq!(
            public_bind_allowed(host, env(&[("COOKIE_SIGNING_KEY", &"k".repeat(64))])),
            Ok(())
        );
    }

    #[test]
    fn watch_is_on_unless_no_watch_is_set() {
        let matches = <DevArgs as clap::Args>::augment_args(clap::Command::new("dev"))
            .try_get_matches_from(["dev"])
            .expect("no required args");
        let config: &PathBuf = matches.get_one("config").expect("config has a default");
        let expected = std::env::var("CHARTER_CONFIG_PATH")
            .map_or_else(|_| PathBuf::from("charter.toml"), PathBuf::from);
        assert_eq!(config, &expected);
        let no_watch = std::env::var("CHARTER_NO_WATCH")
            .ok()
            .and_then(|value| crate::flags::truthy(&value).ok())
            .unwrap_or(false);
        assert_eq!(matches.get_flag("no_watch"), no_watch);

        let matches = <DevArgs as clap::Args>::augment_args(clap::Command::new("dev"))
            .try_get_matches_from(["dev", "--no-watch", "--config", "api.toml"])
            .expect("flags parse");
        assert!(matches.get_flag("no_watch"));
        let config: &PathBuf = matches.get_one("config").expect("config");
        assert_eq!(config.as_path(), std::path::Path::new("api.toml"));
    }

    #[test]
    fn reseed_and_force_are_independent_flags() {
        let matches = <DevArgs as clap::Args>::augment_args(clap::Command::new("dev"))
            .try_get_matches_from(["dev", "--force", "--reseed"])
            .expect("both flags parse together");
        assert!(matches.get_flag("force"));
        assert!(matches.get_flag("reseed"));
    }

    #[test]
    fn seeds_on_a_fresh_database() {
        assert_eq!(
            dev_admin_action(false, false, false, false),
            Ok(DevAdminAction::Seed)
        );
        assert_eq!(
            dev_admin_action(false, false, true, false),
            Ok(DevAdminAction::Seed)
        );
    }

    #[test]
    fn keeps_existing_dev_admin_without_reseed() {
        assert_eq!(
            dev_admin_action(true, false, false, false),
            Ok(DevAdminAction::KeepExisting)
        );
    }

    #[test]
    fn rotates_existing_dev_admin_with_reseed() {
        assert_eq!(
            dev_admin_action(true, false, true, false),
            Ok(DevAdminAction::Rotate)
        );
    }

    #[test]
    fn refuses_foreign_admins_without_force() {
        assert_eq!(
            dev_admin_action(false, true, false, false),
            Err(EXISTING_ADMINS_REFUSAL)
        );
        assert_eq!(
            dev_admin_action(false, true, true, false),
            Err(EXISTING_ADMINS_REFUSAL)
        );
    }

    #[test]
    fn force_alone_starts_without_seeding() {
        assert_eq!(
            dev_admin_action(false, true, false, true),
            Ok(DevAdminAction::SkipSeeding)
        );
    }

    #[test]
    fn force_with_reseed_seeds_alongside_foreign_admins() {
        assert_eq!(
            dev_admin_action(false, true, true, true),
            Ok(DevAdminAction::Seed)
        );
    }

    #[test]
    fn dev_admin_present_never_refuses_even_with_foreign_admins() {
        assert_eq!(
            dev_admin_action(true, true, false, false),
            Ok(DevAdminAction::KeepExisting)
        );
        assert_eq!(
            dev_admin_action(true, true, true, false),
            Ok(DevAdminAction::Rotate)
        );
        assert_eq!(
            dev_admin_action(true, true, false, true),
            Ok(DevAdminAction::KeepExisting)
        );
        assert_eq!(
            dev_admin_action(true, true, true, true),
            Ok(DevAdminAction::Rotate)
        );
    }
}
