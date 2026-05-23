use std::io;
use std::process::Command;

use axum::Router;
use metadata::SetupState;

pub async fn run(addr: &str, start: bool) -> io::Result<()> {
    if start {
        start_compose()?;
    }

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

    let app = Router::new()
        .merge(api::router())
        .nest("/v1/metadata", metadata::router(pool, setup));

    let listener = tokio::net::TcpListener::bind(addr).await?;

    println!("listening on {addr}");

    axum::serve(listener, app).await
}

/// Best-effort extraction of the `host[:port]/dbname` for log messages so
/// operators know which database the server is pointing at. Never includes
/// the password; on parse failure, falls back to a neutral placeholder.
fn database_host_from_env() -> String {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return "<DATABASE_URL unset>".to_string();
    };
    // Strip scheme.
    let after_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(&url);
    // Drop credentials (everything up to and including the last `@` before
    // the host segment). Use the first `@` since passwords shouldn't contain
    // unescaped `@`; if they do, the URL is already malformed.
    let after_creds = after_scheme
        .split_once('@')
        .map(|(_, r)| r)
        .unwrap_or(after_scheme);
    // Trim query string.
    let trimmed = after_creds.split('?').next().unwrap_or(after_creds);
    trimmed.to_string()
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
