//! `Resources::create` and `Resources::delete` put the registry write and the
//! resource's DDL in one transaction. These drive the failure paths: a table
//! that can't be created, a table that can't be dropped, and a name Charter
//! refuses outright.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::Arc;

use integration_tests::raw_postgres;
use kernel::db::{CreateResource, Pool, Resources};
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;

struct Harness {
    pool: Pool,
    resources: Resources,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> Harness {
    let (pool, container) = raw_postgres().await;
    let resources = Resources::new(Arc::new(kernel::db::Postgres::new(
        pool.as_postgres().expect("pg").clone(),
    )));
    Harness {
        pool,
        resources,
        _container: container,
    }
}

fn named(name: &str) -> CreateResource {
    CreateResource {
        name: name.to_owned(),
        ..CreateResource::default()
    }
}

async fn exec(pool: &Pool, sql: &'static str) {
    sqlx::query(sql)
        .execute(pool.as_postgres().expect("pg"))
        .await
        .expect("run setup sql");
}

async fn registry_rows_named(pool: &Pool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM metadata_resources WHERE name = $1")
        .bind(name)
        .fetch_one(pool.as_postgres().expect("pg"))
        .await
        .expect("count registry rows")
}

async fn relation_exists(pool: &Pool, name: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(format!("public.{name}"))
        .fetch_one(pool.as_postgres().expect("pg"))
        .await
        .expect("check relation")
}

async fn index_names(pool: &Pool, table: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT indexname FROM pg_indexes WHERE tablename = $1 ORDER BY indexname")
        .bind(table)
        .fetch_all(pool.as_postgres().expect("pg"))
        .await
        .expect("list indexes")
}

async fn count_posts(pool: &Pool) -> i64 {
    sqlx::query_scalar(r#"SELECT count(*) FROM "posts""#)
        .fetch_one(pool.as_postgres().expect("pg"))
        .await
        .expect("count posts")
}

#[tokio::test]
async fn a_failed_table_create_leaves_no_registry_row() {
    let harness = fresh_db().await;

    // A view under the resource's table name: the resource's DDL can't build
    // an index on it, so the whole create has to come apart.
    exec(&harness.pool, "CREATE VIEW widgets AS SELECT 1 AS x").await;

    harness
        .resources
        .create(named("widgets"))
        .await
        .expect_err("create must fail while the name is taken by a view");

    assert_eq!(
        registry_rows_named(&harness.pool, "widgets").await,
        0,
        "a resource whose table can't be built must not stay in the registry"
    );
}

#[tokio::test]
async fn a_new_resource_table_comes_with_its_standard_indexes() {
    let harness = fresh_db().await;
    harness
        .resources
        .create(named("posts"))
        .await
        .expect("create posts");

    assert_eq!(
        index_names(&harness.pool, "posts").await,
        vec!["idx_posts_data_gin", "posts_pkey"]
    );
}

#[tokio::test]
async fn deleting_a_resource_and_its_table_is_all_or_nothing() {
    let harness = fresh_db().await;
    let created = harness
        .resources
        .create(named("posts"))
        .await
        .expect("create posts");
    exec(
        &harness.pool,
        r#"INSERT INTO "posts" (data) VALUES ('{"title":"hello"}'::jsonb)"#,
    )
    .await;

    // A dependent view blocks `DROP TABLE`, so the registry delete has to roll
    // back with it rather than leave the table orphaned.
    exec(
        &harness.pool,
        r#"CREATE VIEW post_titles AS SELECT id FROM "posts""#,
    )
    .await;

    harness
        .resources
        .delete(created.id)
        .await
        .expect_err("delete must fail while the table can't be dropped");

    assert_eq!(
        registry_rows_named(&harness.pool, "posts").await,
        1,
        "the registry row must survive a failed drop"
    );
    assert_eq!(
        count_posts(&harness.pool).await,
        1,
        "the data table and its rows must survive a failed drop"
    );
}

#[tokio::test]
async fn recreating_a_deleted_resource_starts_with_an_empty_table() {
    let harness = fresh_db().await;
    let first = harness
        .resources
        .create(named("posts"))
        .await
        .expect("create posts");
    exec(
        &harness.pool,
        r#"INSERT INTO "posts" (data) VALUES ('{"title":"gone"}'::jsonb)"#,
    )
    .await;

    assert!(
        harness.resources.delete(first.id).await.expect("delete"),
        "deleting an existing resource reports a change"
    );
    assert!(
        !relation_exists(&harness.pool, "posts").await,
        "the data table goes with the resource"
    );

    let second = harness
        .resources
        .create(named("posts"))
        .await
        .expect("recreate posts");

    assert_ne!(second.id, first.id);
    assert_eq!(
        count_posts(&harness.pool).await,
        0,
        "a recreated resource must not adopt the deleted one's rows"
    );
}

#[tokio::test]
async fn a_resource_named_like_a_metadata_table_is_refused_on_delete_too() {
    let harness = fresh_db().await;

    harness
        .resources
        .create(named("metadata_users"))
        .await
        .expect_err("create refuses Charter's own namespace");
    assert_eq!(
        registry_rows_named(&harness.pool, "metadata_users").await,
        0
    );

    // Seeded past `create`, standing in for a row an older build let through.
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO metadata_resources (name) VALUES ('metadata_users') RETURNING id",
    )
    .fetch_one(harness.pool.as_postgres().expect("pg"))
    .await
    .expect("seed a registry row");

    harness
        .resources
        .delete(id)
        .await
        .expect_err("delete refuses Charter's own namespace");

    assert_eq!(
        registry_rows_named(&harness.pool, "metadata_users").await,
        1,
        "a refused delete must roll back"
    );
    assert!(
        relation_exists(&harness.pool, "metadata_users").await,
        "the auth table must still be there"
    );
}
