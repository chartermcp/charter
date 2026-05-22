use std::io;
use std::process::Command;

use axum::{Router, routing::get};

pub async fn run(addr: &str, start: bool) -> io::Result<()> {
    if start {
        start_compose()?;
    }

    let app = Router::new().route("/", get(|| async { "Hello, World!" }));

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
