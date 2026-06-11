use std::process::Command;
use std::{io, sync::Arc};

use auth::{AuthConfig, AuthState};
use axum::Router;
use db::{Postgres, PostgresLedger};
use kernel::connect_from_env;
use metadata::SetupState;
use queue::PostgresQueue;
use serde_json::json;

use crate::jobs;

pub(crate) async fn run(addr: &str, start: bool, setup_token: Option<String>) -> io::Result<()> {
    if start {
        start_compose()?;
    }

    // Jaeger v2's default config only accepts traces over OTLP — disable
    // the metrics and logs exporters to avoid noisy `Unimplemented` errors.
    // Swap Jaeger for a full OTel Collector pipeline to re-enable them.
    // let otel = otel::Otel::builder()
    //     .service_name("snaapi")
    //     .service_version(env!("CARGO_PKG_VERSION"))
    //     .otlp_endpoint_from_env()
    //     .disable_metrics()
    //     .disable_logs()
    //     .install_tracing_subscriber()
    //     .env_filter(default_log_filter())
    //     .build()
    //     .map_err(|e| io::Error::other(format!("init otel: {e}")))?;

    let pool = connect_from_env()
        .await
        .map_err(|e| io::Error::other(format!("connect to database: {e}")))?;
    let db = Arc::new(Postgres::new(pool.clone()));
    let ledger =
        Arc::new(PostgresLedger::new(pool.clone()).with_enrich(json!({ "service": "api" })));
    let queue = Arc::new(PostgresQueue::new(pool.clone()));
    let db_host = database_host_from_env();

    // Apply migrations on every start. Schema readiness is a startup concern;
    // it is distinct from "setup", which is whether the first user has been
    // created. Once migrations are applied, seed the `/v1/metadata` gate from
    // the setup table so those routes stay closed (503) until setup completes.
    let setup = match db::ensure_schema(
        &pool,
        &[webhooks::STATEMENTS, fields::STATEMENTS, ledger::STATEMENTS],
    )
    .await
    {
        Ok(()) => {
            println!("migrations applied on {db_host}");
            match setup::Setup::new(pool.clone()).is_installed().await {
                Ok(result) if result.is_installed => {
                    println!("setup complete; /v1/metadata is open");
                    SetupState::new(true)
                }
                Ok(_) => {
                    println!(
                        "setup incomplete; /v1/metadata returns 503 \
                         until the first user is created"
                    );
                    SetupState::new(false)
                }
                Err(err) => {
                    eprintln!("warning: setup probe failed on {db_host}: {err}");
                    SetupState::new(false)
                }
            }
        }
        Err(err) => {
            eprintln!(
                "warning: applying migrations failed on {db_host}: {err}\n\
                 requests under /v1/metadata will return 503 until the schema is initialized"
            );
            SetupState::new(false)
        }
    };

    // Install verification config. Env first; the `--setup-token` flag overrides
    // the `SNAAPI_SETUP_TOKEN` env fallback. When the instance isn't installed
    // yet and no install mechanism is configured, mint a one-time bootstrap
    // token so a bare `snaapi serve` can still complete setup. The generated
    // token lives only in memory and is regenerated on every start.
    let install = build_install_config(addr, setup_token, setup.is_ready());
    let auth_config = AuthConfig::from_env();
    let auth_state = AuthState::new(pool.clone(), auth_config);

    // The same `setup` flag gates the api data-plane/auth surface and the
    // metadata registry router, so a single install opens both.
    let app_state = api::AppState::new(
        db.clone(),
        ledger.clone(),
        queue.clone(),
        auth_state.clone(),
        setup.clone(),
    );

    let mut app = Router::new().merge(api::router(app_state)).nest(
        "/v1/metadata",
        metadata::router(pool.clone(), setup, auth_state, install),
    );

    // Server-rendered docs site at `/docs`, powered by the same OpenAPI spec
    // the API serves. Opt out with `SNAAPI_DISABLE_DOCS=1`.
    if docs::disabled_from_env() {
        println!("docs site disabled (SNAAPI_DISABLE_DOCS)");
    } else {
        let api_name = std::env::var("SNAAPI_API_NAME").unwrap_or("snaapi".to_owned());

        app = app.merge(docs::router(
            db.clone(),
            api_name,
            env!("CARGO_PKG_VERSION"),
        ));
        println!("docs site mounted at /docs (set SNAAPI_DISABLE_DOCS=1 to disable)");
    }

    // let app = otel.instrument(app);

    // Optional in-process queue worker. Defaults to ON so a single
    // `snaapi serve` is a complete environment; set `SNAAPI_RUN_QUEUE=0`
    // (or `false`/`off`/`no`) when a dedicated `snaapi work` process owns
    // job consumption.
    let (worker_shutdown_tx, worker_handle) = if inline_worker_enabled() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let worker = jobs::register(
            queue::Worker::new(pool.clone())
                .queues(vec![
                    "default".to_owned(),
                    "imports".to_owned(),
                    "webhooks".to_owned(),
                ])
                .concurrency(inline_worker_concurrency()), //.with_otel(otel.clone()),
        );
        let handle = tokio::spawn(worker.run(async move {
            let _ = rx.await;
        }));
        println!(
            "queue worker running in-process \
             (set SNAAPI_RUN_QUEUE=0 to delegate to a separate `snaapi work`)"
        );
        (Some(tx), Some(handle))
    } else {
        println!(
            "queue worker disabled in this process (SNAAPI_RUN_QUEUE=0); \
             run `snaapi work` elsewhere to consume jobs"
        );
        (None, None)
    };

    let listener = tokio::net::TcpListener::bind(addr).await?;

    println!("listening on {addr}");

    let serve = axum::serve(listener, app);

    let serve_result = tokio::select! {
        res = serve => Some(res),
        _ = tokio::signal::ctrl_c() => {
            println!("\nshutdown requested, draining…");
            None
        }
    };

    if let Some(tx) = worker_shutdown_tx {
        let _ = tx.send(());
    }
    if let Some(handle) = worker_handle {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("queue worker exited with error: {e}"),
            Err(e) => eprintln!("queue worker task panicked: {e}"),
        }
    }

    // otel.shutdown();
    serve_result.unwrap_or(Ok(()))
}

/// Assemble the install verification config and print first-run guidance.
///
/// Precedence: the `--setup-token` flag (already resolved from
/// `SNAAPI_SETUP_TOKEN` by clap) overrides the env-loaded token. When the
/// instance isn't installed yet and neither the console nor a token is
/// configured, a one-time bootstrap token is generated, printed, and used —
/// so a bare `snaapi serve` on an empty database can still complete setup.
fn build_install_config(
    addr: &str,
    setup_token: Option<String>,
    installed: bool,
) -> metadata::InstallConfig {
    let mut install = metadata::InstallConfig::from_env();
    if let Some(token) = setup_token {
        install.setup_token = Some(token);
    }

    if installed {
        return install;
    }

    let console_configured = install.console_url.is_some() && install.api_id.is_some();
    match (&install.setup_token, console_configured) {
        // A token is already configured (flag or env): point at the endpoint
        // without echoing the operator's secret.
        (Some(_), _) => {
            println!(
                "setup incomplete; POST http://{addr}/v1/metadata/setup with your \
                 setup token as `Authorization: Bearer <token>` to install"
            );
        }
        // Console-managed install: the original "setup incomplete" message
        // already covers it.
        (None, true) => {}
        // Nothing configured: mint and print a one-time bootstrap token.
        (None, false) => {
            let token = auth::tokens::random_api_key(auth::tokens::DEFAULT_API_KEY_PREFIX);
            println!(
                "no console or setup token configured; generated a one-time setup \
                 token (regenerated each start):\n  {token}\n  install with: \
                 curl -X POST http://{addr}/v1/metadata/setup \\\n    \
                 -H \"Authorization: Bearer {token}\" \\\n    \
                 -H 'content-type: application/json' \\\n    \
                 -d '{{\"name\":\"Admin\",\"email\":\"you@example.com\",\"password\":\"<8+ chars>\"}}'"
            );
            install.setup_token = Some(token);
        }
    }

    install
}

/// `SNAAPI_RUN_QUEUE` controls whether `snaapi serve` also runs a queue
/// worker in-process. Default: enabled. Recognized falsy values: `0`, `false`,
/// `off`, `no` (case-insensitive). Anything else, including unset, is enabled.
fn inline_worker_enabled() -> bool {
    std::env::var("SNAAPI_RUN_QUEUE").map_or(true, |v| {
        !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

/// Optional override for the in-process worker's concurrency. Default 4,
/// matching the `--concurrency` flag on `snaapi work`.
fn inline_worker_concurrency() -> usize {
    std::env::var("SNAAPI_RUN_QUEUE_CONCURRENCY")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .filter(|n: &usize| *n > 0)
        .unwrap_or(4)
}

/// Best-effort extraction of the `host[:port]/dbname` for log messages so
/// operators know which database the server is pointing at. Never includes
/// the password; on parse failure, falls back to a neutral placeholder.
fn database_host_from_env() -> String {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return "<DATABASE_URL unset>".to_owned();
    };
    // Strip scheme.
    let after_scheme = url.split_once("://").map_or(&*url, |(_, r)| r);
    // Drop credentials (everything up to and including the last `@` before
    // the host segment). Use the first `@` since passwords shouldn't contain
    // unescaped `@`; if they do, the URL is already malformed.
    let after_creds = after_scheme
        .split_once('@')
        .map_or(after_scheme, |(_, r)| r);
    // Trim query string.
    let trimmed = after_creds.split('?').next().unwrap_or(after_creds);
    trimmed.to_owned()
}

/// Honor `RUST_LOG` if set, but default-suppress sqlx's per-statement query
/// logs unless the user explicitly opted in by naming `sqlx` in `RUST_LOG`.
fn default_log_filter() -> String {
    let base = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_owned());
    if base.contains("sqlx") {
        base
    } else {
        format!("{base},sqlx=warn")
    }
}

fn start_compose() -> io::Result<()> {
    println!("starting compose.yaml database");

    let status = Command::new("docker")
        .args(["compose", "up", "-d"])
        .status()?;

    if !status.success() {
        return Err(io::Error::other(format!(
            "docker compose up failed with status {status}"
        )));
    }

    Ok(())
}
