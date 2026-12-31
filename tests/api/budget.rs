use std::sync::{Arc, Mutex};

use app::support::authz::Action;
use laravel::db;
use laravel::testing::prelude::*;

use crate::support::{ALL, posts};

const JSON_API: &str = "application/vnd.api+json";

fn record_statements() -> Arc<Mutex<Vec<String>>> {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let sink = statements.clone();

    db::listen(move |query| sink.lock().expect("statements").push(query.sql.clone()));

    statements
}

fn count(statements: &Arc<Mutex<Vec<String>>>) -> usize {
    std::mem::take(&mut *statements.lock().expect("statements")).len()
}

#[laravel::test]
async fn a_request_costs_one_statement_once_the_token_is_cached(app: Application) -> laravel::Result<()> {
    let api = posts(
        &app,
        &[
            (Action::Read, ALL),
            (Action::Create, ALL),
            (Action::Update, ALL),
            (Action::Delete, ALL),
        ],
    )
    .await?;
    let statements = record_statements();

    // the first request in a process also loads the registry snapshot, which is shared and cached
    app.get("/v1/posts").token(&api.token).await.assert_ok();
    count(&statements);

    // cold token: the lookup, then the resource statement
    let other = app::support::tokens::issue(&api.user, "other", Some(3600)).await?;
    count(&statements);
    app.get("/v1/posts").token(&other.token).await.assert_ok();
    assert_eq!(count(&statements), 2, "cold token");

    // warm: the token comes from the cache (the memory store in tests; with the database store
    // the cache read is the first of the two allowed statements)
    app.get("/v1/posts?title__contains=a&_sort=-views&_limit=5&fields=title")
        .token(&api.token)
        .await
        .assert_ok();
    assert_eq!(count(&statements), 1, "list");

    let created = app
        .post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "one" } } }))
        .header("content-type", JSON_API)
        .await;
    created.assert_created();
    // user lookup + role lookup + begin + write + ledger insert + commit + webhook lookup
    assert_eq!(count(&statements), 7, "create");

    let id = created.json()["data"]["id"].as_str().expect("id").to_string();

    app.get(format!("/v1/posts/{id}")).token(&api.token).await.assert_ok();
    assert_eq!(count(&statements), 1, "show");

    app.patch(format!("/v1/posts/{id}"))
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "id": id, "attributes": { "views": 1 } } }))
        .header("content-type", JSON_API)
        .await
        .assert_ok();
    // user lookup + role lookup + begin + locked read for the diff + write + ledger insert + commit
    // + webhook lookup
    assert_eq!(count(&statements), 8, "update");

    app.delete(format!("/v1/posts/{id}"))
        .token(&api.token)
        .await
        .assert_no_content();
    // user lookup + role lookup + begin + delete returning the row + ledger insert + commit
    // + webhook lookup
    assert_eq!(count(&statements), 7, "delete");

    // refused requests never reach the database
    app.get("/v1/posts?_sort=body")
        .token(&api.token)
        .await
        .assert_bad_request();
    app.get("/v1/nothing").token(&api.token).await.assert_not_found();
    assert_eq!(count(&statements), 0, "rejected");

    Ok(())
}
