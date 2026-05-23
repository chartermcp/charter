//! Shared harness for outside-in integration tests. One `TestApp::spawn()` per
//! test gives a private Postgres container + a real HTTP server on an ephemeral
//! port, so tests can run in parallel without coordination.

use std::net::SocketAddr;
use std::time::Duration;

use auth::{AuthConfig, AuthState};
use db::Pool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;

pub struct TestApp {
    pub address: SocketAddr,
    pub base_url: String,
    pub client: reqwest::Client,
    pub pool: Pool,
    _container: ContainerAsync<Postgres>,
    _server: tokio::task::JoinHandle<()>,
}

impl TestApp {
    pub async fn spawn() -> Self {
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

        let pool = PgPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&url)
            .await
            .expect("connect to test postgres");

        db::auth::ensure_schema(&pool)
            .await
            .expect("apply auth schema");

        let config = AuthConfig {
            cookie_signing_key: vec![0xAB; 64],
            session_ttl: Duration::from_secs(60 * 60),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
        };
        let state = AuthState::new(pool.clone(), config);
        let app = api::router_with_auth(state);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let address = listener.local_addr().expect("local_addr");
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("axum::serve");
        });

        let client = reqwest::Client::builder()
            .cookie_store(true)
            .build()
            .expect("build reqwest client");

        Self {
            base_url: format!("http://{address}"),
            address,
            client,
            pool,
            _container: container,
            _server: server,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }
}
