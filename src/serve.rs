use std::io;

use axum::{Router, routing::get};

pub async fn run(addr: &str) -> io::Result<()> {
    let app = Router::new().route("/", get(|| async { "Hello, World!" }));

    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("listening on {addr}");
    axum::serve(listener, app).await
}
