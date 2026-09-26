//! One migrated Postgres for integration tests, with each test in its own
//! transaction. Dropping the guard rolls that transaction back.

use std::collections::HashSet;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions};
use sqlx::{ConnectOptions, Connection};

use super::{Error, Pool, Result, migrate};

/// Every test binary takes this lock on the shared database, so Postgres
/// tests run one at a time instead of deadlocking on DDL.
const SUITE_LOCK_KEY: i64 = 0x4348_4152;

static MIGRATED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static PRIVATE_DB_SEQ: AtomicU64 = AtomicU64::new(0);

/// Pool held inside one open transaction on the shared database.
///
/// Drop ends that session, so Postgres rolls the transaction back, then
/// releases the suite lock. Callers must keep this value alive for the whole test.
#[must_use = "dropping the guard rolls the test transaction back"]
pub struct TransactionGuard {
    cleanup: Cleanup,
}

impl TransactionGuard {
    /// The pool tests and the HTTP server share. One connection, so every
    /// query sees the same uncommitted transaction.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.cleanup.pool
    }
}

/// A database created for one test and dropped with this value.
///
/// A transaction cannot cover two sessions or another process. Those tests
/// get their own database on the same server instead.
#[must_use = "dropping the guard drops the private database"]
pub struct PrivateDatabase {
    url: String,
    cleanup: Cleanup,
}

impl PrivateDatabase {
    /// Connection URL for a child process. Includes the database name.
    #[must_use]
    #[allow(clippy::missing_const_for_fn)]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Pool connected to [`Self::url`] with the requested size.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.cleanup.pool
    }
}

struct Cleanup {
    pool: PgPool,
    lock: Option<PgConnection>,
    lock_pid: i32,
    /// Backend for the single transactional connection. Private databases
    /// have several, and those are ended by database name instead.
    pool_pid: Option<i32>,
    drop_database: Option<String>,
    /// Server URL the suite lock was taken on, used to open a fresh session
    /// at cleanup. Not the private database's URL.
    database_url: String,
}

impl Drop for TransactionGuard {
    fn drop(&mut self) {
        finish(&mut self.cleanup);
    }
}

impl Drop for PrivateDatabase {
    fn drop(&mut self) {
        finish(&mut self.cleanup);
    }
}

/// `Pool::close` has to run on the runtime that owns the sockets. Tests use a
/// current-thread runtime, and `Drop` is already on that runtime's only
/// thread, so waiting for `close` there never finishes. A new connection on
/// its own runtime can end the backends directly: the test transaction rolls
/// back, then the suite lock session is ended.
fn finish(cleanup: &mut Cleanup) {
    let database_url = cleanup.database_url.clone();
    let drop_database = cleanup.drop_database.take();
    let lock_pid = cleanup.lock_pid;
    let pool_pid = cleanup.pool_pid.take();
    // Hold the lock connection until the helper has ended it. Dropping the
    // socket now would only schedule a close on the test runtime.
    let lock = cleanup.lock.take();

    std::thread::scope(|scope| {
        drop(
            scope
                .spawn(|| end_sessions(database_url, drop_database, lock_pid, pool_pid))
                .join(),
        );
    });
    drop(lock);
}

fn end_sessions(
    database_url: String,
    drop_database: Option<String>,
    lock_pid: i32,
    pool_pid: Option<i32>,
) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async move {
        let Ok(options) = database_url.parse::<PgConnectOptions>() else {
            return;
        };
        let Ok(mut conn) = options.connect().await else {
            return;
        };
        if let Some(name) = drop_database.as_deref() {
            drop(terminate_and_drop(&mut conn, name).await);
        }
        if let Some(pid) = pool_pid {
            drop(terminate_backend(&mut conn, pid).await);
        }
        // A replaced pool connection would have a different pid, and it is
        // still inside the test transaction.
        drop(terminate_idle_transactions(&mut conn, lock_pid).await);
        drop(terminate_backend(&mut conn, lock_pid).await);
        drop(conn.close().await);
    });
}

/// `TEST_DATABASE_URL` when the suite should use a server that is already running.
#[must_use]
pub fn configured_database_url() -> Option<String> {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        return None;
    };
    let url = url.trim().to_owned();
    if url.is_empty() {
        return None;
    }
    Some(url)
}

/// Open `database_url` inside a transaction, migrating it first if needed.
///
/// # Errors
///
/// Connection, migration, and lock failures.
pub async fn connect_transactional(database_url: &str) -> Result<TransactionGuard> {
    let mut lock = lock_shared(database_url).await?;
    let lock_pid = match backend_pid(&mut lock).await {
        Ok(pid) => pid,
        Err(err) => {
            close_lock(lock).await;
            return Err(err);
        }
    };
    if let Err(err) = ensure_migrated(database_url).await {
        close_lock(lock).await;
        return Err(err);
    }
    let pool = match transactional_pool(database_url).await {
        Ok(pool) => pool,
        Err(err) => {
            close_lock(lock).await;
            return Err(err);
        }
    };
    let pool_pid = match pool_backend_pid(&pool).await {
        Ok(pid) => pid,
        Err(err) => {
            pool.close().await;
            close_lock(lock).await;
            return Err(err);
        }
    };
    Ok(TransactionGuard {
        cleanup: Cleanup {
            pool,
            lock: Some(lock),
            lock_pid,
            pool_pid: Some(pool_pid),
            drop_database: None,
            database_url: database_url.to_owned(),
        },
    })
}

/// Create a database on the server in `database_url`, migrate it, and connect
/// with `max_connections`.
///
/// # Errors
///
/// Connection, migration, and lock failures.
pub async fn connect_private(database_url: &str, max_connections: u32) -> Result<PrivateDatabase> {
    let mut lock = lock_shared(database_url).await?;
    let lock_pid = match backend_pid(&mut lock).await {
        Ok(pid) => pid,
        Err(err) => {
            close_lock(lock).await;
            return Err(err);
        }
    };
    let name = format!(
        "charter_it_{}_{}",
        process::id(),
        PRIVATE_DB_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    if let Err(err) = create_database(&mut lock, &name).await {
        close_lock(lock).await;
        return Err(err);
    }
    let url = match url_for_database(database_url, &name) {
        Ok(url) => url,
        Err(err) => {
            drop(terminate_and_drop(&mut lock, &name).await);
            close_lock(lock).await;
            return Err(err);
        }
    };
    let pool = match PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
    {
        Ok(pool) => pool,
        Err(err) => {
            drop(terminate_and_drop(&mut lock, &name).await);
            close_lock(lock).await;
            return Err(err.into());
        }
    };
    if let Err(err) = migrate(&Pool::Postgres(pool.clone())).await {
        pool.close().await;
        drop(terminate_and_drop(&mut lock, &name).await);
        close_lock(lock).await;
        return Err(err);
    }
    Ok(PrivateDatabase {
        url,
        cleanup: Cleanup {
            pool,
            lock: Some(lock),
            lock_pid,
            pool_pid: None,
            drop_database: Some(name),
            database_url: database_url.to_owned(),
        },
    })
}

async fn close_lock(conn: PgConnection) {
    drop(conn.close().await);
}

async fn backend_pid(conn: &mut PgConnection) -> Result<i32> {
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *conn)
        .await?;
    Ok(pid)
}

async fn pool_backend_pid(pool: &PgPool) -> Result<i32> {
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(pool)
        .await?;
    Ok(pid)
}

async fn terminate_backend(conn: &mut PgConnection, pid: i32) -> Result<()> {
    sqlx::query("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn terminate_idle_transactions(conn: &mut PgConnection, lock_pid: i32) -> Result<()> {
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() \
           AND pid <> pg_backend_pid() \
           AND pid <> $1 \
           AND state = 'idle in transaction'",
    )
    .bind(lock_pid)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn lock_shared(database_url: &str) -> Result<PgConnection> {
    let options: PgConnectOptions = database_url.parse()?;
    let mut conn = options.connect().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(SUITE_LOCK_KEY)
        .execute(&mut conn)
        .await?;
    Ok(conn)
}

async fn ensure_migrated(database_url: &str) -> Result<()> {
    if migrated_urls()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(database_url)
    {
        return Ok(());
    }
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect(database_url)
        .await?;
    let migrated = migrate(&Pool::Postgres(pool.clone())).await;
    pool.close().await;
    migrated?;
    migrated_urls()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(database_url.to_owned());
    Ok(())
}

fn migrated_urls() -> &'static Mutex<HashSet<String>> {
    MIGRATED.get_or_init(|| Mutex::new(HashSet::new()))
}

async fn transactional_pool(database_url: &str) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .max_lifetime(None)
        .idle_timeout(None)
        // The default ping runs before `before_acquire`. An aborted
        // transaction fails that ping and the pool would replace the
        // session, dropping the test's uncommitted rows with it.
        .test_before_acquire(false)
        .after_connect(|conn, _meta| Box::pin(async move { begin_outer(conn).await }))
        .before_acquire(|conn, _meta| Box::pin(async move { checkout(conn).await }))
        .after_release(|conn, _meta| Box::pin(async move { checkin(conn).await }))
        .connect(database_url)
        .await
        .map_err(Into::into)
}

#[allow(clippy::mem_forget)]
async fn begin_outer(conn: &mut PgConnection) -> std::result::Result<(), sqlx::Error> {
    let transaction = Connection::begin(&mut *conn).await?;
    // Leave BEGIN open and the sqlx depth at 1. The app's later `commit`
    // then releases a savepoint instead of committing the test.
    std::mem::forget(transaction);
    Ok(())
}

async fn checkout(conn: &mut PgConnection) -> std::result::Result<bool, sqlx::Error> {
    recover_aborted(conn).await?;
    sqlx::query("SAVEPOINT charter_checkout")
        .execute(&mut *conn)
        .await?;
    Ok(true)
}

async fn checkin(conn: &mut PgConnection) -> std::result::Result<bool, sqlx::Error> {
    release_checkout(conn).await?;
    Ok(true)
}

async fn recover_aborted(conn: &mut PgConnection) -> std::result::Result<(), sqlx::Error> {
    match sqlx::query("SELECT 1").execute(&mut *conn).await {
        Ok(_) => Ok(()),
        Err(err) if is_sqlstate(&err, "25P02") => release_checkout(conn).await,
        Err(err) => Err(err),
    }
}

/// A failed statement aborts the whole transaction. Roll back to this
/// checkout's savepoint so earlier checkouts stay in the outer transaction.
async fn release_checkout(conn: &mut PgConnection) -> std::result::Result<(), sqlx::Error> {
    match sqlx::query("RELEASE SAVEPOINT charter_checkout")
        .execute(&mut *conn)
        .await
    {
        Ok(_) => Ok(()),
        Err(err) if is_sqlstate(&err, "25P02") => {
            sqlx::query("ROLLBACK TO SAVEPOINT charter_checkout")
                .execute(&mut *conn)
                .await?;
            sqlx::query("RELEASE SAVEPOINT charter_checkout")
                .execute(&mut *conn)
                .await?;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn is_sqlstate(err: &sqlx::Error, state: &str) -> bool {
    err.as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == state)
}

async fn create_database(conn: &mut PgConnection, name: &str) -> Result<()> {
    let ident = quoted_ident(name)?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {ident}")))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn terminate_and_drop(conn: &mut PgConnection, name: &str) -> Result<()> {
    let ident = quoted_ident(name)?;
    let drop_sql = format!("DROP DATABASE IF EXISTS {ident}");
    let mut last_in_use = None;
    for _ in 0..20 {
        sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = $1 AND pid <> pg_backend_pid()",
        )
        .bind(name)
        .execute(&mut *conn)
        .await?;
        match sqlx::raw_sql(sqlx::AssertSqlSafe(drop_sql.clone()))
            .execute(&mut *conn)
            .await
        {
            Ok(_) => return Ok(()),
            Err(err) if is_sqlstate(&err, "55006") => {
                last_in_use = Some(err);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(err) => return Err(err.into()),
        }
    }
    last_in_use.map_or_else(
        || Err(Error::Internal(format!("could not drop database {name}"))),
        |err| Err(err.into()),
    )
}

fn quoted_ident(name: &str) -> Result<String> {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.starts_with(|c: char| c.is_ascii_lowercase());
    if !ok {
        return Err(Error::Internal(format!(
            "refusing to interpolate database name `{name}`"
        )));
    }
    Ok(format!("\"{name}\""))
}

fn url_for_database(url: &str, database: &str) -> Result<String> {
    let (without_query, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };
    let scheme = without_query
        .find("://")
        .map_or(0, |index| index.saturating_add(3));
    if scheme == 0 {
        return Err(Error::Internal(format!(
            "database url `{url}` has no scheme"
        )));
    }
    let rest = without_query.get(scheme..).ok_or_else(|| {
        Error::Internal(format!("database url `{url}` is shorter than its scheme"))
    })?;
    let base = match rest.find('/') {
        Some(offset) => without_query
            .get(..scheme.saturating_add(offset))
            .ok_or_else(|| Error::Internal(format!("database url `{url}` has no host")))?,
        None => without_query,
    };
    let mut rewritten = format!("{base}/{database}");
    if let Some(query) = query {
        rewritten.push('?');
        rewritten.push_str(query);
    }
    Ok(rewritten)
}

#[cfg(test)]
mod tests {
    use super::url_for_database;

    #[test]
    fn rewrites_the_database_name_and_keeps_the_query() {
        let url = url_for_database(
            "postgres://postgres:postgres@localhost:5432/charter_test?sslmode=disable",
            "charter_it_1_0",
        )
        .expect("url");
        assert_eq!(
            url,
            "postgres://postgres:postgres@localhost:5432/charter_it_1_0?sslmode=disable"
        );
    }

    #[test]
    fn appends_a_database_when_the_url_has_none() {
        let url = url_for_database("postgres://localhost:5432", "postgres").expect("url");
        assert_eq!(url, "postgres://localhost:5432/postgres");
    }
}
