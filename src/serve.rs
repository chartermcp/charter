use std::io;
use std::process::Command;

use axum::Router;

pub async fn run(addr: &str, start: bool) -> io::Result<()> {
    if start {
        start_compose()?;
    }

    let pool = db::connect_from_env()
        .await
        .map_err(|e| io::Error::other(format!("connect to database: {e}")))?;

    let app = Router::new()
        .merge(api::router())
        .nest("/v1/metadata", metadata::router(pool));

    let listener = tokio::net::TcpListener::bind(addr).await?;

    println!("listening on {addr}");

    axum::serve(listener, app).await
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
