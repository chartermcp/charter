use std::io;
use std::process::Command;

use axum::Router;
use metadata::SetupState;

pub(crate) async fn run(addr: &str, start: bool) -> io::Result<()> {
    if start {
        start_compose()?;
    }

    // Jaeger v2's default config only accepts traces over OTLP — disable
    // the metrics and logs exporters to avoid noisy `Unimplemented` errors.
    // Swap Jaeger for a full OTel Collector pipeline to re-enable them.
    let otel = otel::Otel::builder()
        .service_name("snaapi")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint_from_env()
        .disable_metrics()
        .disable_logs()
        .install_tracing_subscriber()
        .env_filter(default_log_filter())
        .build()
        .map_err(|e| io::Error::other(format!("init otel: {e}")))?;

    let pool = db::connect_from_env()
        .await
        .map_err(|e| io::Error::other(format!("connect to database: {e}")))?;

    let db_host = database_host_from_env();

    let setup = match config::ensure_schema(&pool).await {
        Ok(()) => {
            println!("schema initialized on {db_host}");
            SetupState::new(true)
        }
        Err(err) => {
            eprintln!(
                "warning: schema setup failed on {db_host}: {err}\n\
                 requests under /v1/metadata will return 503 until the schema is initialized"
            );
            SetupState::new(false)
        }
    };

    if let Err(err) = db::auth::ensure_schema(&pool).await {
        eprintln!("warning: auth schema setup failed on {db_host}: {err}");
    } else {
        println!("auth schema initialized on {db_host}");
    }

    let auth_state = auth::AuthState::new(pool.clone(), auth::AuthConfig::from_env());

    let app = otel.instrument(
        Router::new()
            .merge(api::router_with_auth(auth_state))
            .nest("/v1/metadata", metadata::router(pool, setup)),
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;

    println!("listening on {addr}");

    let serve = axum::serve(listener, app);

    tokio::select! {
        res = serve => {
            otel.shutdown();
            return res;
        }
        _ = tokio::signal::ctrl_c() => {
            println!("\nshutdown requested, flushing telemetry…");
        }
    }

    otel.shutdown();
    Ok(())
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
