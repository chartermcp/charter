//! Shared Postgres URL for the integration suite, plus the pools tests hold.

use kernel::db::Pool;
use kernel::db::testing::{PrivateDatabase, TransactionGuard};
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;

struct SharedServer {
    url: String,
    _container: Option<testcontainers::ContainerAsync<Postgres>>,
}

static SERVER: OnceCell<SharedServer> = OnceCell::const_new();

/// URL of the one Postgres this process uses.
///
/// `TEST_DATABASE_URL` when set. Otherwise a single `postgres:17-alpine`
/// container started on first use and kept for the process.
pub async fn database_url() -> &'static str {
    SERVER.get_or_init(init_server).await.url.as_str()
}

async fn init_server() -> SharedServer {
    if let Some(url) = kernel::db::testing::configured_database_url() {
        return SharedServer {
            url,
            _container: None,
        };
    }
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("start postgres container");
    let host = container.get_host().await.expect("container host");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("container port");
    let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    SharedServer {
        url,
        _container: Some(container),
    }
}

/// The shared database, migrated, with one connection held in a transaction.
///
/// Drop the guard to roll the transaction back. The pool has one connection
/// so the test and the HTTP server share that uncommitted session.
pub async fn raw_postgres() -> (Pool, TransactionGuard) {
    let url = database_url().await;
    let guard = kernel::db::testing::connect_transactional(url)
        .await
        .expect("open transactional postgres");
    let pool = Pool::Postgres(guard.pool().clone());
    (pool, guard)
}

/// A short-lived database on the same server, with a normal pool.
///
/// `max_connections(8)` covers two queue workers at `.concurrency(4)` plus
/// the test's own queries. A transaction cannot span those sessions.
pub async fn private_postgres() -> PrivateDatabase {
    let url = database_url().await;
    kernel::db::testing::connect_private(url, 8)
        .await
        .expect("open private postgres")
}
