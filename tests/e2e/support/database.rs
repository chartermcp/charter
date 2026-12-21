//! Per-test Postgres databases for the black-box suite.

use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use tokio_postgres::{Client, NoTls};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Server URL plus the unique database created for one test.
#[derive(Debug)]
pub(super) struct Database {
    /// URL of the maintenance database used to create and drop the test database.
    pub(super) admin_url: String,
    /// URL of the per-test database.
    pub(super) url: String,
    /// Per-test database name.
    pub(super) name: String,
}

impl Database {
    /// Create a unique database for one test.
    ///
    /// # Panics
    ///
    /// Panics when Postgres is unreachable or the user cannot `CREATE DATABASE`.
    pub(super) async fn create() -> Self {
        let admin_url = admin_database_url().await;
        let name = unique_name();
        let child_url = replace_database(&admin_url, &name);

        let client = connect(&admin_url).await;
        client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "could not CREATE DATABASE {name}: {error}. The DATABASE_URL user must be allowed to create databases"
                )
            });

        Self {
            admin_url,
            url: child_url,
            name,
        }
    }

    /// Drop the per-test database from `Drop`, which cannot `.await`.
    pub(super) fn drop_blocking(&self) {
        let admin_url = self.admin_url.clone();
        let name = self.name.clone();
        // INTENTIONAL: Drop cannot report a join failure; leftover DBs are named uniquely.
        let _ = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("drop-database runtime");
            runtime.block_on(async move {
                if let Ok(client) = try_connect(&admin_url).await {
                    // INTENTIONAL: teardown is best-effort after the test has already finished.
                    let _ = client
                        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
                        .await;
                }
            });
        })
        .join();
    }
}

async fn admin_database_url() -> String {
    if let Ok(url) = env::var("DATABASE_URL")
        && !url.trim().is_empty()
    {
        return url;
    }

    if let Some(url) = database_url_from_dotenv().await {
        return url;
    }

    panic!("DATABASE_URL is missing; set it in the environment or the repo `.env`");
}

async fn database_url_from_dotenv() -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".env");
    // INTENTIONAL: a missing `.env` means the caller must set DATABASE_URL.
    let contents = tokio::fs::read_to_string(path).await.ok()?;

    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "DATABASE_URL" {
            continue;
        }
        let value = unquote(value.trim());
        if !value.is_empty() {
            return Some(value);
        }
    }

    None
}

fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn unique_name() -> String {
    let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("charter_e2e_{}_{n}", std::process::id())
}

fn replace_database(url: &str, name: &str) -> String {
    let (without_query, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };

    let slash = without_query
        .rfind('/')
        .unwrap_or_else(|| panic!("DATABASE_URL is missing a database name: {url}"));
    let mut replaced = format!("{}{name}", &without_query[..=slash]);
    if let Some(query) = query {
        replaced.push('?');
        replaced.push_str(query);
    }
    replaced
}

async fn connect(url: &str) -> Client {
    try_connect(url)
        .await
        .unwrap_or_else(|error| panic!("could not connect to Postgres at {url}: {error}"))
}

async fn try_connect(url: &str) -> Result<Client, tokio_postgres::Error> {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await?;
    tokio::spawn(async move {
        // INTENTIONAL: the connection task ends when the client is dropped.
        let _ = connection.await;
    });
    Ok(client)
}
