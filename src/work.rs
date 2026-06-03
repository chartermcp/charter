use std::io;

use crate::jobs;
use kernel::connect_from_env;

pub(crate) async fn run(queues: Vec<String>, concurrency: usize) -> io::Result<()> {
    let otel = otel::Otel::builder()
        .service_name("snaapi-work")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint_from_env()
        .disable_metrics()
        .disable_logs()
        .install_tracing_subscriber()
        .env_filter(default_log_filter())
        .build()
        .map_err(|e| io::Error::other(format!("init otel: {e}")))?;

    let pool = connect_from_env()
        .await
        .map_err(|e| io::Error::other(format!("connect to database: {e}")))?;

    if let Err(err) = db::ensure_schema(
        &pool,
        &[webhooks::STATEMENTS, fields::STATEMENTS, ledger::STATEMENTS],
    )
    .await
    {
        eprintln!(
            "warning: schema setup failed: {err}\n\
             worker will retry on every claim until the schema is initialized"
        );
    }

    let worker = queue::Worker::new(pool)
        .queues(queues.clone())
        .concurrency(concurrency)
        .with_otel(otel.clone());
    let worker = jobs::register(worker);

    println!("worker pulling from {queues:?} with concurrency {concurrency}");

    let shutdown = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            eprintln!("ctrl_c handler failed: {e}");
        }
        println!("\nshutdown requested, draining in-flight jobs…");
    };

    let result = worker
        .run(shutdown)
        .await
        .map_err(|e| io::Error::other(format!("worker exited: {e}")));

    otel.shutdown();
    result
}

/// Same default-filter behavior as `serve.rs` so `RUST_LOG` works
/// identically across the two subcommands.
fn default_log_filter() -> String {
    let base = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_owned());
    if base.contains("sqlx") {
        base
    } else {
        format!("{base},sqlx=warn")
    }
}
