//! Minimal SQLite harness for dual-backend smoke / e2e tests (no testcontainers).

use std::path::PathBuf;

use kernel::db::Pool;

/// Open a migrated in-memory SQLite pool (single connection).
///
/// Prefer [`raw_sqlite_file`] when the pool needs more than one connection
/// (HTTP server, concurrent claims) — plain `:memory:` is per-connection.
pub async fn raw_sqlite() -> Pool {
    let options = kernel::db::ConnectOptions::new("sqlite::memory:").with_max_connections(1);
    let pool = kernel::db::connect(&options)
        .await
        .expect("connect sqlite memory");
    kernel::db::migrate(&pool).await.expect("migrate sqlite");
    pool
}

/// Open a migrated file-backed SQLite pool under a temp directory.
///
/// The returned [`tempfile::TempDir`] must be held for as long as the pool is
/// used — dropping it deletes the database file.
pub async fn raw_sqlite_file() -> (Pool, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir for sqlite");
    let path: PathBuf = dir.path().join("charter.db");
    let url = format!("sqlite:{}", path.display());
    let options = kernel::db::ConnectOptions::new(url).with_max_connections(5);
    let pool = kernel::db::connect(&options)
        .await
        .expect("connect sqlite file");
    kernel::db::migrate(&pool).await.expect("migrate sqlite");
    (pool, dir)
}
