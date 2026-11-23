use server::{Server, ServerOptions, TlsConfig, TlsConfigError};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

/// Usage examples and env settings appended to `serve --help`. Only the
/// settings with no flag are listed; everything else is documented inline
/// on its own flag as clap's `[env: NAME=…]` fallback.
const EXAMPLES: &str = "\
Examples:
  charter serve
  charter serve --port 8080
  charter serve --no-docs --no-mcp --no-llms
  charter serve --no-console
  charter serve --no-worker
  charter serve --tls-cert /path/to/cert.pem --tls-key /path/to/key.pem \\
    --tls-client-ca /path/to/client-ca.pem --health-addr 127.0.0.1:3001

Environment:
  DATABASE_URL                  Postgres URL (required)
  DATABASE_MAX_CONNECTIONS      Pool size [default: 10]
  CHARTER_HTTP_WORKERS          HTTP worker threads [default: available cores]
  CHARTER_STATEMENT_TIMEOUT_MS  Postgres statement_timeout in ms [default: none]
  CHARTER_DISABLE_CONSOLE       Leave /console unmounted (1, true, on, yes)
  CHARTER_DISABLE_ORGANIZATIONS Leave /api/orgs unmounted (1, true, on, yes)
  CHARTER_DISABLE_INVITATIONS   Disable invitation create/accept (1, true, on, yes)
  CHARTER_DISABLE_SSO           Disable org OIDC SSO (1, true, on, yes)
  CHARTER_SETUP_TOKEN           One-time /setup secret, at least 32 characters";

/// Run the production API server
///
/// Serves the REST API, the OpenAPI document, the docs page, the llms.txt
/// endpoints, and the MCP endpoint from a single process, backed by the
/// database named by DATABASE_URL (postgres://…), read from the environment
/// or ./.env. DATABASE_URL is required.
///
/// CHARTER_SETUP_TOKEN, when set to at least 32 characters, serves /setup
/// until the first operator is created. It has no flag. charter dev ignores
/// it. A shorter value refuses to start.
///
/// Every surface is enabled by default; the --no-* flags turn individual ones
/// off. For local work reach for `charter dev`, which enables everything and
/// prints the URLs on startup.
// One bool per `--no-*` opt-out flag; grouping them into an enum would only
// obscure the clap derive.
#[expect(clippy::struct_excessive_bools)]
// clap renders these doc comments verbatim as help text, so rustdoc's backtick
// convention would put literal backticks in front of the user.
#[expect(clippy::doc_markdown)]
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct ServeArgs {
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

    // clap's default `bool` parser rejects anything but byte-exact
    // `"true"`/`"false"`, which would abort on `CHARTER_DISABLE_DOCS=1`,
    // hence `value_parser`. Names reuse the `CHARTER_DISABLE_*` vars
    // `crates/server/src/lib.rs` already gates each router mount on.
    /// Disable the docs page
    #[arg(long, env = "CHARTER_DISABLE_DOCS", value_parser = crate::flags::truthy)]
    no_docs: bool,

    /// Disable the OpenAPI document endpoints
    #[arg(long, env = "CHARTER_DISABLE_OPENAPI", value_parser = crate::flags::truthy)]
    no_openapi: bool,

    /// Disable the /llms.txt and /llms-full.txt endpoints
    #[arg(long, env = "CHARTER_DISABLE_LLMS", value_parser = crate::flags::truthy)]
    no_llms: bool,

    /// Disable the /registry registry endpoints
    #[arg(long, env = "CHARTER_DISABLE_REGISTRY", value_parser = crate::flags::truthy)]
    no_registry: bool,

    /// Disable the /mcp MCP server endpoint
    #[arg(long, env = "CHARTER_DISABLE_MCP_SERVER", value_parser = crate::flags::truthy)]
    no_mcp: bool,

    /// Skip applying the database schema on startup
    ///
    /// By default the server applies the schema once, right after connecting,
    /// so a fresh database needs no separate `charter migrate` step. Set this
    /// for a deployment that migrates out-of-band and wants a missing table
    /// to be a hard error.
    #[arg(long, env = "CHARTER_DISABLE_SCHEMA_INIT", value_parser = crate::flags::truthy)]
    no_schema_init: bool,

    /// Disable the console
    #[arg(long, env = "CHARTER_DISABLE_CONSOLE", value_parser = crate::flags::truthy)]
    no_console: bool,

    /// Disable platform organizations
    #[arg(long, env = "CHARTER_DISABLE_ORGANIZATIONS", value_parser = crate::flags::truthy)]
    no_organizations: bool,

    /// Disable organization invitations
    #[arg(long, env = "CHARTER_DISABLE_INVITATIONS", value_parser = crate::flags::truthy)]
    no_invitations: bool,

    /// Disable org-scoped OIDC SSO
    #[arg(long, env = "CHARTER_DISABLE_SSO", value_parser = crate::flags::truthy)]
    no_sso: bool,

    /// Disable the in-process background job worker
    ///
    /// On by default: `serve` consumes the same queues `charter work` does.
    /// Pass this when you run `charter work` as its own process so job
    /// throughput can scale independently of HTTP throughput.
    #[arg(long, env = "CHARTER_DISABLE_WORKER", value_parser = crate::flags::truthy, default_value_t = false)]
    no_worker: bool,

    /// Max in-flight jobs for the embedded worker; ignored with --no-worker
    #[arg(
        long,
        value_name = "N",
        env = "CHARTER_WORKER_CONCURRENCY",
        default_value_t = server::DEFAULT_WORKER_CONCURRENCY
    )]
    worker_concurrency: usize,

    /// Server certificate chain (file path or PEM); requires --tls-key
    #[arg(
        long,
        value_name = "PATH_OR_PEM",
        env = "CHARTER_TLS_CERT",
        allow_hyphen_values = true
    )]
    tls_cert: Option<String>,

    /// Matching private key (file path or PEM); requires --tls-cert
    #[arg(
        long,
        value_name = "PATH_OR_PEM",
        env = "CHARTER_TLS_KEY",
        allow_hyphen_values = true
    )]
    tls_key: Option<String>,

    /// Client trust anchor (file path or PEM); omit for HTTPS without client auth
    #[arg(
        long,
        value_name = "PATH_OR_PEM",
        env = "CHARTER_TLS_CLIENT_CA",
        allow_hyphen_values = true
    )]
    tls_client_ca: Option<String>,

    /// Plaintext /healthz listener; required when TLS cert and key are set
    #[arg(long, value_name = "ADDR", env = "CHARTER_HEALTH_ADDR")]
    health_addr: Option<SocketAddr>,
}

impl ServeArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        // Environment-only: a URL with credentials never lands in shell
        // history or `ps`, and the sizing knobs follow it into one place.
        let database_url = crate::settings::database_url()?;
        let max_connections =
            crate::settings::env_number("DATABASE_MAX_CONNECTIONS", |key| std::env::var(key))?
                .unwrap_or(kernel::db::DEFAULT_MAX_CONNECTIONS);
        let workers =
            crate::settings::env_number("CHARTER_HTTP_WORKERS", |key| std::env::var(key))?;
        let statement_timeout_ms: Option<u64> =
            crate::settings::env_number("CHARTER_STATEMENT_TIMEOUT_MS", |key| std::env::var(key))?;

        let mut db_options =
            kernel::db::ConnectOptions::new(database_url).with_max_connections(max_connections);
        if let Some(timeout_ms) = statement_timeout_ms {
            db_options = db_options.with_statement_timeout_ms(timeout_ms);
        }

        let setup_token_hash = setup_token_hash_from(|key| std::env::var(key))?;
        let (tls, health_addr) = self.resolve_tls()?;
        let paid = super::license::paid_features(
            self.no_console,
            self.no_organizations,
            self.no_invitations,
            self.no_sso,
        )?;

        Server::new(
            SocketAddr::new(self.host, self.port),
            db_options,
            workers,
            env!("CARGO_PKG_VERSION"),
            ServerOptions {
                docs_enabled: !self.no_docs,
                openapi_enabled: !self.no_openapi,
                llms_enabled: !self.no_llms,
                registry_enabled: !self.no_registry,
                mcp_enabled: !self.no_mcp,
                schema_init_enabled: !self.no_schema_init,
                worker_enabled: !self.no_worker,
                worker_concurrency: self.worker_concurrency,
                telemetry: ctx.telemetry(),
                // `serve` claims nothing about the environment: APP_ENV and
                // the bind address decide how strict startup is.
                app_env: server::AppEnv::Unspecified,
                tls,
                health_addr,
                console_enabled: paid.console,
                organizations_enabled: paid.organizations,
                invitations_enabled: paid.invitations,
                sso_enabled: paid.sso,
                setup_token_hash,
                ..ServerOptions::default()
            }
            .apply_env_opt_outs(),
        )
        .run()?;

        Ok(())
    }

    /// Validate TLS flag combinations, load path-or-PEM material, and build
    /// a [`TlsConfig`] before any listener binds.
    fn resolve_tls(&self) -> crate::Result<(Option<TlsConfig>, Option<SocketAddr>)> {
        let plan = tls_flag_plan(
            self.tls_cert.as_deref(),
            self.tls_key.as_deref(),
            self.tls_client_ca.as_deref(),
            self.health_addr,
            SocketAddr::new(self.host, self.port),
        )?;

        let Some(plan) = plan else {
            return Ok((None, None));
        };

        let cert_pem = load_pem_material("--tls-cert", plan.cert)?;
        let key_pem = load_pem_material("--tls-key", plan.key)?;
        let client_ca_pem = match plan.client_ca {
            Some(ca) => Some(load_pem_material("--tls-client-ca", ca)?),
            None => None,
        };

        let tls = TlsConfig::from_pem(&cert_pem, &key_pem, client_ca_pem.as_deref())
            .map_err(|err| tls_config_error(&err))?;

        Ok((Some(tls), Some(plan.health_addr)))
    }
}

/// Minimum length of `CHARTER_SETUP_TOKEN`. Shorter values are easy to guess
/// and refuse to start the server.
const MIN_SETUP_TOKEN_CHARS: usize = 32;

/// Hash of `CHARTER_SETUP_TOKEN`, or `None` when it is unset or empty.
///
/// `lookup` is injected so tests can drive it without mutating the process
/// environment, which the suite cannot do safely while tests run in parallel.
fn setup_token_hash_from(
    lookup: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> crate::Result<Option<String>> {
    match lookup("CHARTER_SETUP_TOKEN") {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(crate::CliError::new(
            crate::Code::ConfigInvalidEnv,
            "CHARTER_SETUP_TOKEN is not valid Unicode",
        )),
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) if value.chars().count() < MIN_SETUP_TOKEN_CHARS => Err(crate::CliError::new(
            crate::Code::ConfigInvalidEnv,
            format!("CHARTER_SETUP_TOKEN must be at least {MIN_SETUP_TOKEN_CHARS} characters"),
        )
        .with_step("Generate one with `openssl rand -base64 32`.")),
        Ok(value) => Ok(Some(server::tokens::hash_api_key(&value))),
    }
}

/// Values needed to build TLS after flag-combination checks pass.
#[derive(Debug)]
struct TlsFlagPlan<'a> {
    cert: &'a str,
    key: &'a str,
    client_ca: Option<&'a str>,
    health_addr: SocketAddr,
}

/// Check TLS flag combinations without reading files or binding sockets.
///
/// Returns `Ok(None)` when TLS is off; `Ok(Some(...))` when cert and key are
/// both set and the remaining flags are consistent.
fn tls_flag_plan<'a>(
    cert: Option<&'a str>,
    key: Option<&'a str>,
    client_ca: Option<&'a str>,
    health_addr: Option<SocketAddr>,
    api_addr: SocketAddr,
) -> crate::Result<Option<TlsFlagPlan<'a>>> {
    match (cert, key) {
        (None, None) => {
            if client_ca.is_some() {
                return Err(invalid_tls(
                    "--tls-client-ca requires --tls-cert and --tls-key",
                ));
            }
            if health_addr.is_some() {
                return Err(invalid_tls(
                    "--health-addr requires --tls-cert and --tls-key",
                ));
            }
            Ok(None)
        }
        (Some(_), None) => Err(invalid_tls("--tls-cert requires --tls-key")),
        (None, Some(_)) => Err(invalid_tls("--tls-key requires --tls-cert")),
        (Some(cert), Some(key)) => {
            let Some(health_addr) = health_addr else {
                return Err(invalid_tls(
                    "--tls-cert/--tls-key require --health-addr (no default)",
                ));
            };
            if health_addr == api_addr {
                return Err(invalid_tls(
                    "--health-addr must differ from the API bind address (--host/--port)",
                ));
            }
            Ok(Some(TlsFlagPlan {
                cert,
                key,
                client_ca,
                health_addr,
            }))
        }
    }
}

fn invalid_tls(summary: impl Into<String>) -> crate::CliError {
    crate::CliError::new(crate::Code::ConfigInvalidTls, summary).with_step(
        "Pass matching --tls-cert and --tls-key, a distinct --health-addr, and optional --tls-client-ca.",
    )
}

/// True when `value` is inline PEM rather than a filesystem path.
fn looks_like_pem(value: &str) -> bool {
    value.contains("-----BEGIN")
}

/// Read PEM bytes from an inline value or a filesystem path.
fn load_pem_material(flag: &str, value: &str) -> crate::Result<Vec<u8>> {
    if looks_like_pem(value) {
        return Ok(value.as_bytes().to_vec());
    }

    let path = Path::new(value);
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(crate::CliError::new(
            crate::Code::FileNotFound,
            format!("{flag}: file not found"),
        )
        .with_detail(value.to_owned())
        .with_step(format!("Check the path passed to {flag}."))),
        Err(err) => Err(crate::CliError::new(
            crate::Code::FileUnreadable,
            format!("{flag}: could not read file"),
        )
        .with_detail(format!("{value}: {err}"))
        .with_step(format!("Check permissions on the path passed to {flag}."))),
    }
}

fn tls_config_error(err: &TlsConfigError) -> crate::CliError {
    let summary = match err {
        TlsConfigError::InvalidCert(msg) => {
            format!("--tls-cert: unparseable PEM ({msg})")
        }
        TlsConfigError::InvalidKey(msg) => {
            format!("--tls-key: unparseable PEM ({msg})")
        }
        TlsConfigError::CertKeyMismatch(msg) => {
            format!("--tls-cert/--tls-key: mismatch ({msg})")
        }
        TlsConfigError::InvalidClientCa(msg) => {
            format!("--tls-client-ca: unparseable CA ({msg})")
        }
        TlsConfigError::ClientVerifier(msg) => {
            format!("--tls-client-ca: could not build client verifier ({msg})")
        }
    };

    crate::CliError::new(crate::Code::ConfigInvalidTls, summary)
        .with_detail(err.to_string())
        .with_step("Pass a path or PEM that parses, with a matching cert and key.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use std::net::{Ipv4Addr, SocketAddr};

    /// Catches a malformed derive under `cargo test` rather than at first run.
    #[test]
    fn the_derive_is_well_formed() {
        crate::args::Cli::command().debug_assert();
    }

    #[test]
    fn looks_like_pem_detects_begin_marker() {
        assert!(looks_like_pem(
            "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----"
        ));
        assert!(looks_like_pem(
            "prefix\n-----BEGIN PRIVATE KEY-----\nkey\n-----END PRIVATE KEY-----"
        ));
        assert!(!looks_like_pem("/etc/ssl/certs/origin.pem"));
        assert!(!looks_like_pem("certs/server.crt"));
        assert!(!looks_like_pem("BEGIN CERTIFICATE without dashes"));
    }

    #[test]
    fn tls_flag_plan_allows_plaintext_when_all_unset() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        assert!(
            tls_flag_plan(None, None, None, None, api)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn tls_flag_plan_rejects_cert_without_key() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let err = tls_flag_plan(Some("cert.pem"), None, None, None, api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--tls-cert"));
        assert!(err.summary().contains("--tls-key"));
    }

    #[test]
    fn tls_flag_plan_rejects_key_without_cert() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let err = tls_flag_plan(None, Some("key.pem"), None, None, api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--tls-key"));
        assert!(err.summary().contains("--tls-cert"));
    }

    #[test]
    fn tls_flag_plan_rejects_client_ca_without_cert_and_key() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let err = tls_flag_plan(None, None, Some("ca.pem"), None, api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--tls-client-ca"));
    }

    #[test]
    fn tls_flag_plan_rejects_health_addr_without_cert_and_key() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let health = SocketAddr::from((Ipv4Addr::LOCALHOST, 3001));
        let err = tls_flag_plan(None, None, None, Some(health), api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--health-addr"));
    }

    #[test]
    fn tls_flag_plan_rejects_tls_without_health_addr() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let err = tls_flag_plan(Some("cert.pem"), Some("key.pem"), None, None, api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--health-addr"));
    }

    #[test]
    fn tls_flag_plan_rejects_health_addr_equal_to_api_bind() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let err =
            tls_flag_plan(Some("cert.pem"), Some("key.pem"), None, Some(api), api).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidTls);
        assert!(err.summary().contains("--health-addr"));
        assert!(err.summary().contains("differ"));
    }

    #[test]
    fn tls_flag_plan_accepts_complete_tls_flags() {
        let api = SocketAddr::from((Ipv4Addr::LOCALHOST, 3000));
        let health = SocketAddr::from((Ipv4Addr::LOCALHOST, 3001));
        let plan = tls_flag_plan(
            Some("cert.pem"),
            Some("key.pem"),
            Some("ca.pem"),
            Some(health),
            api,
        )
        .unwrap()
        .expect("TLS should be on");
        assert_eq!(plan.cert, "cert.pem");
        assert_eq!(plan.key, "key.pem");
        assert_eq!(plan.client_ca, Some("ca.pem"));
        assert_eq!(plan.health_addr, health);
    }

    #[test]
    fn load_pem_material_reads_inline_pem() {
        let pem = "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----";
        let bytes = load_pem_material("--tls-cert", pem).unwrap();
        assert_eq!(bytes, pem.as_bytes());
    }

    #[test]
    fn load_pem_material_maps_missing_path_to_file_not_found() {
        let err = load_pem_material("--tls-cert", "/no/such/cert.pem").unwrap_err();
        assert_eq!(err.code(), crate::Code::FileNotFound);
        assert!(err.summary().contains("--tls-cert"));
    }

    fn serve_help() -> String {
        let mut cmd = crate::args::Cli::command();
        cmd.find_subcommand_mut("serve")
            .map_or_else(String::new, |serve| serve.render_long_help().to_string())
    }

    #[test]
    fn setup_token_unset_or_empty_leaves_setup_closed() {
        assert!(
            setup_token_hash_from(|_| Err(std::env::VarError::NotPresent))
                .unwrap()
                .is_none()
        );
        assert!(
            setup_token_hash_from(|_| Ok(String::new()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn setup_token_shorter_than_32_characters_is_refused() {
        let err = setup_token_hash_from(|_| Ok("too-short".to_owned())).unwrap_err();
        assert_eq!(err.code(), crate::Code::ConfigInvalidEnv);
        assert!(err.summary().contains("32"));
    }

    #[test]
    fn setup_token_is_stored_as_a_hash() {
        let secret = "0123456789abcdef0123456789abcdef";
        let hash = setup_token_hash_from(|_| Ok(secret.to_owned()))
            .unwrap()
            .expect("hash");
        assert_eq!(hash, server::tokens::hash_api_key(secret));
        assert_ne!(hash, secret);
    }

    #[test]
    fn help_mentions_the_console_switches() {
        let help = serve_help();
        assert!(
            help.contains("--no-console"),
            "serve help should document --no-console"
        );
        assert!(
            help.contains("CHARTER_DISABLE_CONSOLE"),
            "serve help should document CHARTER_DISABLE_CONSOLE"
        );
        assert!(
            help.contains("CHARTER_SETUP_TOKEN"),
            "serve help should document CHARTER_SETUP_TOKEN"
        );
    }
}
