#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod audit;
mod console_host;
mod handlers;
mod http;
pub mod jobs;
mod middleware;
pub mod pro_features;
mod router;
mod services;
mod state;
mod telemetry;
mod tls;

pub use console_host::{console_disabled_from_env, console_router};
pub use handlers::metadata::{
    disabled_from_env as metadata_disabled_from_env, router as metadata_router,
};
pub use handlers::openapi::{
    disabled_from_env as openapi_disabled_from_env, router as openapi_router,
};
pub use handlers::setup::router as setup_router;
pub use pro_features::{
    ProFeatures, invitations_disabled_from_env, organizations_disabled_from_env,
    sso_disabled_from_env,
};
pub use router::{router, router_with_v1_extra, v1_runtime_router, v1_runtime_router_with};
pub use services::auth::PasswordPolicy;
pub use services::auth::config::{AppEnv, AuthConfig, RuntimeProfile, generate_cookie_signing_key};
pub use services::auth::oauth::{OAuthProviders, Provider, ProviderConfig};
pub use services::auth::{password, tokens};
pub use services::control_plane::{ControlPlaneAuth, LocalAdminAuth, Operator, Unauthorized};
pub use services::mail::{
    Address, Body, Envelope, MailConfig, MailConfigError, MailError, Mailable, Mailer, MailerKind,
    OrganizationInvite, OutboundMessage, SmtpConfig,
};
pub use state::{AppState, Backends};
pub use tls::{ClientCertificate, TlsConfig, TlsConfigError};

use std::future::Future;
use std::net::SocketAddr;

use crate::http::JsonApiRespond;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::from_fn_with_state;
use kernel::validation::ErrorDocument;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::CorsLayer;
use tower_http::set_header::SetResponseHeaderLayer;

/// The `/registry` registry routes, already behind `require_admin`.
///
/// Separate from `router` so `--no-registry` can drop just this subtree.
pub fn registry_router(state: AppState) -> Router {
    handlers::metadata::router(state.clone()).layer(from_fn_with_state(
        state,
        middleware::require_admin::require_admin,
    ))
}

/// The env-driven settings of the `/mcp` mount.
///
/// A struct rather than parameters so integration tests can override them
/// without mutating process env, which would race other parallel tests.
#[derive(Debug, Clone, Default)]
pub struct McpSettings {
    /// Narrow to protocol `2026-07-28` only, rejecting older clients.
    pub strict: bool,
    /// Data-plane role `get_record`/`list_records` act as when resolving
    /// permissions. `None` makes them refuse rather than read unscoped.
    pub role: Option<String>,
}

impl McpSettings {
    /// Read `CHARTER_MCP_STRICT` and `CHARTER_MCP_ROLE`.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            strict: mcp_server::strict_from_env(),
            role: mcp_server::role_from_env(),
        }
    }
}

/// The admin `/mcp` tool surface.
///
/// Wired to clear the resource cache when a tool changes the registry. Gated by
/// `require_admin`: several tools mutate the schema, so this is not open to
/// unauthenticated callers.
///
/// Separate from `router` so `--no-mcp` can drop just this subtree. See
/// [`mcp_router_with`] to set [`McpSettings`] explicitly. Resource MCP lives at
/// [`mcp_api_router`].
pub fn mcp_router(state: &AppState) -> Router {
    mcp_router_with(state, McpSettings::from_env())
}

/// [`mcp_router`], but with [`McpSettings`] supplied rather than read from
/// the environment.
pub fn mcp_router_with(state: &AppState, settings: McpSettings) -> Router {
    let cache = state.resource_cache();
    mcp_server::DatabaseService::new(state.db())
        .with_ledger(state.ledger())
        .strict(settings.strict)
        .mcp_role(settings.role)
        .on_schema_change(move || cache.invalidate_all())
        .to_http()
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_admin::require_admin,
        ))
}

/// End-user Resource MCP at `/v1/mcp`: record CRUD authenticated as a normal
/// API principal (Bearer API key or access token), enforcing that user's RBAC.
///
/// Returns a router whose routes are relative to `/v1` (i.e. `/mcp` → public
/// `/v1/mcp`). Merge it into the `/v1` nest ahead of `/{resource}` so the
/// static path wins.
pub fn mcp_api_router(state: &AppState) -> Router {
    let settings = McpSettings::from_env();
    mcp_api_router_with(state, &settings)
}

/// [`mcp_api_router`] with explicit [`McpSettings`] (only `strict` is used).
pub fn mcp_api_router_with(state: &AppState, settings: &McpSettings) -> Router {
    let allowed_hosts = mcp_server::allowed_hosts_for_base_url(&state.auth().config().base_url);
    mcp_server::ApiService::with_deps(
        state.db(),
        state.ledger(),
        state.queue(),
        std::sync::Arc::new(state.webhooks()),
        state.shared_lifecycle_bus(),
    )
    .strict(settings.strict)
    .to_http(allowed_hosts)
    .layer(from_fn_with_state(
        state.clone(),
        middleware::require_api_principal::require_api_principal,
    ))
}

/// Toggles for the optional sub-routers, set from the `serve` flags. Each
/// field is mounted only when both the flag and its env opt-out allow it.
#[expect(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// Mounts the `/docs` site. Cleared by `--no-docs`.
    pub docs_enabled: bool,
    /// Mounts `/openapi.json` and `/openapi.yaml`. Cleared by `--no-openapi`.
    pub openapi_enabled: bool,
    /// Mounts `/llms.txt` and `/llms-full.txt`. Cleared by `--no-llms`.
    pub llms_enabled: bool,
    /// Mounts the `/registry` registry plane. Cleared by `--no-registry`.
    pub registry_enabled: bool,
    /// Mounts the `/mcp` mcp server. Cleared by `--no-mcp`.
    pub mcp_enabled: bool,
    /// Runs [`kernel::db::migrate`] once after connecting. Cleared by
    /// `--no-schema-init` / `CHARTER_DISABLE_SCHEMA_INIT` for deployments
    /// that migrate out-of-band and want a missing table to fail loudly.
    pub schema_init_enabled: bool,
    /// Runs an embedded [`kernel::jobs::Worker`] over [`jobs::QUEUES`] alongside the
    /// HTTP server. On by default under `serve` (cleared by `--no-worker`);
    /// always on under `charter dev`.
    pub worker_enabled: bool,
    /// In-flight job cap for the embedded worker. Ignored when
    /// `worker_enabled` is false.
    pub worker_concurrency: usize,
    /// Telemetry port, threaded onto `AppState` and the embedded worker.
    /// Defaults to [`otel::noop()`].
    pub telemetry: otel::Handle,
    /// What this process is, when the caller knows better than `APP_ENV` does
    /// (`charter dev` declares [`AppEnv::Development`]). Left
    /// [`AppEnv::Unspecified`], the variable decides; see [`RuntimeProfile`].
    pub app_env: AppEnv,
    /// When set, the API listener speaks HTTPS (and optional mTLS). Requires
    /// [`Self::health_addr`] for the plaintext `/healthz` probe listener.
    pub tls: Option<TlsConfig>,
    /// Plaintext bind address serving only `GET /healthz`. Required when
    /// [`Self::tls`] is set; ignored otherwise.
    pub health_addr: Option<SocketAddr>,
    /// Mounts the `/console` site when the license allows it.
    pub console_enabled: bool,
    /// Platform organizations. Requires a license, and organizations not disabled.
    pub organizations_enabled: bool,
    /// Organization invitations. Requires a license and organizations.
    pub invitations_enabled: bool,
    /// Org-scoped OIDC SSO. Requires a license and organizations.
    pub sso_enabled: bool,
    /// SHA-256 of `CHARTER_SETUP_TOKEN`. `None` leaves `/setup` unmounted.
    /// `charter dev` leaves this empty.
    pub setup_token_hash: Option<String>,
    /// MCP strict/role snapshot, read once at composition root.
    pub mcp: McpSettings,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            docs_enabled: true,
            openapi_enabled: true,
            llms_enabled: true,
            registry_enabled: true,
            mcp_enabled: true,
            schema_init_enabled: true,
            worker_enabled: false,
            worker_concurrency: DEFAULT_WORKER_CONCURRENCY,
            telemetry: otel::noop(),
            app_env: AppEnv::Unspecified,
            tls: None,
            health_addr: None,
            // Paid routes stay off until the CLI passes a checked license.
            console_enabled: false,
            organizations_enabled: false,
            invitations_enabled: false,
            sso_enabled: false,
            setup_token_hash: None,
            mcp: McpSettings::default(),
        }
    }
}

impl ServerOptions {
    /// Fold `CHARTER_DISABLE_*` / MCP env opt-outs into the flags once so
    /// mount code does not re-read the environment on every serve.
    #[must_use]
    pub fn apply_env_opt_outs(mut self) -> Self {
        if docs::disabled_from_env() {
            self.docs_enabled = false;
        }
        if docs::llms_disabled_from_env() {
            self.llms_enabled = false;
        }
        if handlers::openapi::disabled_from_env() {
            self.openapi_enabled = false;
        }
        if handlers::metadata::disabled_from_env() {
            self.registry_enabled = false;
        }
        if mcp_server::disabled_from_env() {
            self.mcp_enabled = false;
        }
        if console_disabled_from_env() {
            self.console_enabled = false;
        }
        if organizations_disabled_from_env() {
            self.organizations_enabled = false;
        }
        if invitations_disabled_from_env() {
            self.invitations_enabled = false;
        }
        if sso_disabled_from_env() {
            self.sso_enabled = false;
        }
        self.mcp = McpSettings::from_env();
        self
    }
}

/// In-flight job cap for the embedded worker when nothing says otherwise.
/// Matches `kernel::jobs::Worker`'s own default.
pub const DEFAULT_WORKER_CONCURRENCY: usize = 4;

/// Request body cap applied to every route that doesn't ask for a larger one.
///
/// Matches axum's own implicit default; named so relying on the 2MB limit is
/// a decision this crate makes rather than an accident of the framework.
pub const DEFAULT_BODY_LIMIT: usize = 2 * 1024 * 1024;

/// A year, the shortest max-age browsers accept for preloading.
const HSTS: &str = "max-age=31536000; includeSubDomains";

/// Cross-cutting layers every entry point needs on top of the route-specific
/// gates.
///
/// Adds an explicit body-size cap, baseline security response headers, CORS,
/// and the panic-to-500 guard. Public so the integration-test harness can wrap
/// its router the same way [`Server::run`] does. `trusted_origins` comes from
/// [`AuthConfig::trusted_origins`] (`CHARTER_TRUSTED_ORIGINS`): with none
/// configured, no CORS headers are emitted at all, so browsers fall back to
/// same-origin only. Charter is exposed directly with no proxy in front of
/// it, so none of this is optional.
///
/// HSTS is not set here; it depends on whether cookies are `Secure`, so
/// [`Server::run`] adds it.
pub fn harden(app: Router, trusted_origins: &[String]) -> Router {
    // Innermost, so a panic in a handler or a route-level gate still comes
    // back out through the header layers and carries them.
    app.layer(CatchPanicLayer::custom(panic_response))
        .layer(DefaultBodyLimit::max(DEFAULT_BODY_LIMIT))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // The `/docs` route renders HTML; without this a hostile page could
        // iframe it and phish over a trusted-looking origin.
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(cors_layer(trusted_origins))
}

/// The JSON:API 500 a panicking handler turns into.
///
/// One bad request then fails alone instead of taking the process — and with
/// it, the embedded worker's in-flight job leases. The panic message is logged,
/// never sent: it is as likely to name a table or a token as it is to help the
/// caller.
fn panic_response(panic: Box<dyn std::any::Any + Send + 'static>) -> axum::response::Response {
    let message = match panic.downcast::<&'static str>() {
        Ok(literal) => (*literal).to_owned(),
        Err(other) => other.downcast::<String>().map_or_else(
            |_| "panic payload of an unknown type".to_owned(),
            |owned| *owned,
        ),
    };
    tracing::error!(panic = message, "handler panicked; returning 500");

    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
        "internal_error",
        "Internal Server Error",
        "the server failed to handle this request",
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

/// Same-origin only unless an origin is explicitly trusted; never a
/// wildcard, since data-plane auth rides on cookies and a wildcard origin
/// can't be combined with credentialed requests anyway.
fn cors_layer(trusted_origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = trusted_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();

    if origins.is_empty() {
        return CorsLayer::new();
    }

    CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
}

/// Print the version and the bound addresses. Called only after startup is
/// accepted, so a refused process never claims it is listening.
fn log_listening(
    version: &str,
    tls: bool,
    listener: &tokio::net::TcpListener,
    health: Option<&tokio::net::TcpListener>,
) -> std::io::Result<()> {
    tracing::info!("charter v{version}");
    if tls {
        tracing::info!("listening on https://{}", listener.local_addr()?);
        if let Some(health) = health {
            tracing::info!("listening on http://{}", health.local_addr()?);
        }
    } else {
        tracing::info!("listening on http://{}", listener.local_addr()?);
    }
    Ok(())
}

/// Mount `/setup` when a setup-token hash was configured, and log once when
/// the page can still create the first operator.
async fn mount_setup(app: Router, state: &AppState, token_hash: Option<String>) -> Router {
    let Some(hash) = token_hash else {
        return app;
    };
    match handlers::setup::is_open(state.db()).await {
        Ok(true) => tracing::info!("setup is open at /setup"),
        Ok(false) => {}
        Err(err) => tracing::warn!(error = %err, "could not tell whether setup is open"),
    }
    app.merge(handlers::setup::router(state.clone(), hash))
}

/// A configured HTTP server, ready to run via [`Server::run`].
pub struct Server {
    addr: SocketAddr,
    /// Postgres connection settings, resolved by the caller and passed in so
    /// this crate stays free of environment lookups.
    db: kernel::db::ConnectOptions,
    workers: Option<usize>,
    /// Binary's `CARGO_PKG_VERSION`, shown in the docs header.
    version: &'static str,
    options: ServerOptions,
}

impl Server {
    /// Configure a server; call [`Server::run`] to start it. `workers: None` sizes the
    /// runtime to the host's available parallelism.
    pub const fn new(
        addr: SocketAddr,
        db: kernel::db::ConnectOptions,
        workers: Option<usize>,
        version: &'static str,
        options: ServerOptions,
    ) -> Self {
        Self {
            addr,
            db,
            workers,
            version,
            options,
        }
    }

    /// Build the runtime and block the calling thread until the server shuts down.
    pub fn run(&self) -> std::io::Result<()> {
        // Default to available parallelism so an unset `CHARTER_HTTP_WORKERS`
        // still scales with the host.
        let workers = self.workers.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;

        rt.block_on(async {
            // Bind before connecting to the DB so port conflicts fail fast.
            // With TLS, bind the health listener second so a conflict there
            // drops the API socket before anything accepts.
            let listener = tokio::net::TcpListener::bind(self.addr).await?;
            let health_listener = match (&self.options.tls, self.options.health_addr) {
                (Some(_), Some(health_addr)) => {
                    Some(tokio::net::TcpListener::bind(health_addr).await?)
                }
                (Some(_), None) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "health_addr is required when TLS is enabled",
                    ));
                }
                (None, _) => None,
            };

            // A loopback bind is the one case where an operator who set no
            // APP_ENV can still be taken at their word about this not being a
            // real deployment.
            let profile =
                RuntimeProfile::resolve(self.options.app_env, self.addr.ip().is_loopback());
            let state = AppState::connect(&self.db, profile)
                .await
                .map_err(std::io::Error::other)?
                .with_telemetry(std::sync::Arc::clone(&self.options.telemetry));
            // After the configuration is accepted, so a refused startup never
            // prints a line saying it is serving.
            log_listening(
                self.version,
                self.options.tls.is_some(),
                &listener,
                health_listener.as_ref(),
            )?;

            // Before any router is mounted: the docs renderer queries the
            // registry on first request, so the schema must already exist.
            // sqlx skips already-applied versions, so this is a no-op on an
            // already-migrated database.
            if self.options.schema_init_enabled {
                kernel::db::migrate(&state.pool())
                    .await
                    .map_err(std::io::Error::other)?;
            } else {
                tracing::info!("schema init disabled; assuming an already-migrated database");
            }

            // Resource MCP must live under the same `/v1` nest as records so
            // static `/v1/mcp` beats `/{resource}`; pass it into the core router.
            // Flags already folded through `ServerOptions::apply_env_opt_outs`
            // at the composition root; do not re-read disable env here.
            let mcp_on = self.options.mcp_enabled;
            let under_v1 = mcp_on.then(|| mcp_api_router_with(&state, &self.options.mcp));
            let mut app = mount_setup(
                router_with_v1_extra(state.clone(), under_v1),
                &state,
                self.options.setup_token_hash.clone(),
            )
            .await;
            if self.options.docs_enabled {
                app = app.merge(docs::router(state.db(), display_name(), self.version));
            }
            // Outside the auth/resource middleware so agents can discover the
            // API without credentials — independent of the HTML `/docs` site.
            if self.options.llms_enabled {
                app = app.merge(docs::llms_router(
                    state.db(),
                    display_name(),
                    self.version,
                    state.auth().config().base_url.clone(),
                ));
            }
            // Outside the auth/resource middleware so probes and client
            // generators can read the schema without credentials.
            if self.options.openapi_enabled {
                app = app.merge(handlers::openapi::router_with(
                    state.clone(),
                    handlers::openapi::CatalogCompanions {
                        docs: self.options.docs_enabled,
                        llms: self.options.llms_enabled,
                    },
                ));
            }

            // Pre-gated (`require_admin`), like the `ledger` plane in `router()`.
            if self.options.registry_enabled {
                app = app.merge(registry_router(state.clone()));
            }

            if mcp_on {
                app = app.merge(mcp_router_with(&state, self.options.mcp.clone()));
            }

            {
                let features = ProFeatures::new(
                    self.options.organizations_enabled,
                    self.options.invitations_enabled,
                    self.options.sso_enabled,
                );
                if self.options.console_enabled {
                    app = app.merge(console_router(
                        state.clone(),
                        display_name(),
                        self.version,
                        features,
                        self.options.mcp.clone(),
                        self.options.mcp_enabled,
                    ));
                }
                app = mount_pro_org_routes(app, features, &state, profile.app_env)?;
            }

            // Outermost, after every merge, so it applies to every route:
            // body-size cap, security headers, CORS, and panic recovery.
            let mut app = harden(app, &state.auth().config().trusted_origins);

            // Only where cookies are already `Secure`: over plain HTTP this
            // header is ignored anyway, and on a dev box it would pin
            // localhost to HTTPS in the developer's browser for a year.
            if state.auth().config().cookie_secure {
                app = app.layer(SetResponseHeaderLayer::overriding(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static(HSTS),
                ));
            }

            // Remap TLS peer info inside the HTTP span so client-cert fields
            // land on the same request span otel opens.
            if self.options.tls.is_some() {
                app = app.layer(axum::middleware::from_fn(tls::tls_peer_middleware));
            }

            // Outermost, after every merge, so it sees every route and opens
            // exactly one span per request.
            let app = otel::instrument(app, state.telemetry());

            // Lets the embedded worker observe the same shutdown event axum
            // does, instead of racing a second handler.
            let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
            tokio::spawn(async move {
                shutdown_signal().await;
                // A closed receiver means the server is already unwinding.
                let _ = shutdown_tx.send(true);
            });

            let worker = self.options.worker_enabled.then(|| {
                let pool = state.pool();
                let telemetry = state.telemetry();
                let concurrency = self.options.worker_concurrency;
                let rx = shutdown_rx.clone();
                tracing::info!(
                    queues = ?jobs::QUEUES,
                    concurrency,
                    "starting embedded queue worker"
                );
                tokio::spawn(async move {
                    jobs::worker(pool, telemetry)
                        .concurrency(concurrency)
                        .run(shutdown_when_set(rx))
                        .await
                })
            });

            match (&self.options.tls, health_listener) {
                (Some(tls), Some(health_listener)) => {
                    self.serve_tls(app, listener, tls.clone(), health_listener, shutdown_rx)
                        .await;
                }
                (None, _) => {
                    self.serve_plaintext(app, listener, shutdown_when_set(shutdown_rx))
                        .await;
                }
                (Some(_), None) => {
                    // Validated above; unreachable if options stay consistent.
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "health_addr is required when TLS is enabled",
                    ));
                }
            }

            // `Worker::run` drains in-flight jobs before returning, so joining
            // here gives them the same graceful-shutdown guarantee requests have.
            if let Some(worker) = worker {
                match worker.await {
                    Ok(Ok(())) => tracing::info!("embedded queue worker stopped"),
                    Ok(Err(err)) => tracing::error!(error = %err, "embedded queue worker failed"),
                    Err(err) => tracing::error!(error = %err, "embedded queue worker panicked"),
                }
            }

            Ok(())
        })
    }

    /// Serve `app` until `shutdown` resolves over plain HTTP.
    ///
    /// The signal is passed in rather than awaited here so `run` can hand the
    /// same one to the embedded worker.
    async fn serve_plaintext(
        &self,
        app: Router,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) {
        // `with_connect_info` surfaces the real TCP peer address to handlers
        // via `ConnectInfo`, so throttling can key on it instead of a
        // client-supplied (and therefore spoofable) header.
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await
        .ok();
    }

    /// Serve HTTPS (optional mTLS) on the API listener and plaintext `/healthz`
    /// on `health_listener`, both until the shared shutdown watch fires.
    async fn serve_tls(
        &self,
        app: Router,
        listener: tokio::net::TcpListener,
        tls: TlsConfig,
        health_listener: tokio::net::TcpListener,
        shutdown_rx: tokio::sync::watch::Receiver<bool>,
    ) {
        let tls_listener = tls::TlsListener::new(listener, &tls);
        let api = axum::serve(
            tls_listener,
            app.into_make_service_with_connect_info::<tls::TlsPeerInfo>(),
        )
        .with_graceful_shutdown(shutdown_when_set(shutdown_rx.clone()));

        let health = axum::serve(
            health_listener,
            handlers::health::healthz_only_router().into_make_service(),
        )
        .with_graceful_shutdown(shutdown_when_set(shutdown_rx));

        tokio::select! {
            () = async { api.await.ok(); } => {},
            () = async { health.await.ok(); } => {},
        }
    }
}

/// Docs-header display name, sourced from `CHARTER_API_NAME` (falling back to
/// `"CHARTER API"`, matching `.env.example`).
fn display_name() -> String {
    std::env::var("CHARTER_API_NAME").unwrap_or_else(|_| "Charter API".to_owned())
}

/// Mount `/api/orgs` when organizations are enabled; refuse production invites without SMTP.
fn mount_pro_org_routes(
    mut app: Router,
    features: ProFeatures,
    state: &AppState,
    app_env: AppEnv,
) -> std::io::Result<Router> {
    if features.invitations
        && matches!(app_env, AppEnv::Production)
        && !state.mailer().config().supports_invitations()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invitations require MAIL_MAILER=smtp with MAIL_FROM_ADDRESS in production",
        ));
    }
    if features.organizations {
        app = app.nest(
            "/api/orgs",
            handlers::orgs::router(features).with_state(state.clone()),
        );
    }
    Ok(app)
}

/// Resolve once `rx` sees the shutdown flag set.
///
/// A send error is treated as shutdown too: the only way the sender goes away
/// is the signal task being dropped, which happens when the runtime is already
/// coming down.
async fn shutdown_when_set(mut rx: tokio::sync::watch::Receiver<bool>) {
    drop(rx.wait_for(|&stop| stop).await);
}

// signal handler registration failing is unrecoverable
#[expect(clippy::expect_used)]
async fn shutdown_signal() {
    let ctrl_c = async { tokio::signal::ctrl_c().await.expect("ctrl-c handler") };

    #[cfg(unix)]
    let term = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("sigterm handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();

    tokio::select! { () = ctrl_c => {}, () = term => {} }
}
