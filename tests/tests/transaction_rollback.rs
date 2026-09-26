//! Writes on the shared database disappear when the test guard drops.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::raw_postgres;
use kernel::db::Pool;

const PROBE_EMAIL: &str = "rollback-probe@example.test";

async fn probe_count(pool: &Pool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM metadata_users WHERE email = $1")
        .bind(PROBE_EMAIL)
        .fetch_one(pool.as_postgres().expect("pg"))
        .await
        .expect("count probe user")
}

#[tokio::test]
async fn dropping_the_guard_rolls_back_the_test_transaction() {
    {
        let (pool, _guard) = raw_postgres().await;
        sqlx::query("INSERT INTO metadata_users (name, email) VALUES ($1, $2)")
            .bind("Probe")
            .bind(PROBE_EMAIL)
            .execute(pool.as_postgres().expect("pg"))
            .await
            .expect("insert probe user");
        assert_eq!(probe_count(&pool).await, 1);
    }

    let (pool, _guard) = raw_postgres().await;
    assert_eq!(probe_count(&pool).await, 0);
}
