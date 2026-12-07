//! Soft-delete `onDelete` cascade / restrict / none on relation fields.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

mod common;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const LOCAL_PROFILE: charter_http::RuntimeProfile = charter_http::RuntimeProfile {
    app_env: charter_http::AppEnv::Test,
    loopback_bind: true,
};

async fn spawn(state: charter_http::AppState) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(
            listener,
            charter_http::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });
    format!("http://{address}")
}

async fn create_row(client: &reqwest::Client, base: &str, bearer: &str, resource: &str, attrs: Value) -> String {
    let response = client
        .post(format!("{base}/v1/{resource}"))
        .header("Authorization", bearer)
        .json(&json!({ "data": { "type": resource, "attributes": attrs } }))
        .send()
        .await
        .expect("create");
    assert_eq!(
        response.status(),
        201,
        "create {resource}: {}",
        response.text().await.unwrap()
    );
    let body: Value = response.json().await.expect("json");
    body["data"]["id"].as_str().expect("id").to_owned()
}

#[tokio::test]
async fn default_on_delete_cascades_children_without_child_delete_permission() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    // Field definition names are global and unique — use distinct names so
    // parallel tests do not collide on metadata_fields_name_key.
    register_resource(
        pool,
        "cascade_channels",
        false,
        &[FieldSpec::new("cascade_channel_name", "string").required()],
        &[
            PermSpec::new("user", "create", &["cascade_channel_name"]),
            PermSpec::new("user", "read", &["cascade_channel_name"]),
            PermSpec::new("user", "delete", &[]),
        ],
    )
    .await;
    // Messages: create+read for the author role, but no delete permission.
    // Cascade must still soft-delete them when the channel goes away.
    register_resource(
        pool,
        "cascade_messages",
        false,
        &[
            FieldSpec::new("cascade_body", "string").required(),
            FieldSpec::new("cascade_channel_id", "relation")
                .relation("cascade_channels")
                .required(),
        ],
        &[
            PermSpec::new("user", "create", &["cascade_body", "cascade_channel_id"]),
            PermSpec::new("user", "read", &["cascade_body", "cascade_channel_id"]),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base = spawn(state).await;
    let client = reqwest::Client::new();

    let channel_id = create_row(
        &client,
        &base,
        &bearer,
        "cascade_channels",
        json!({ "cascade_channel_name": "general" }),
    )
    .await;
    let _message_id = create_row(
        &client,
        &base,
        &bearer,
        "cascade_messages",
        json!({ "cascade_body": "hello", "cascade_channel_id": channel_id }),
    )
    .await;

    let delete = client
        .delete(format!("{base}/v1/cascade_channels/{channel_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("delete channel");
    assert_eq!(delete.status(), 204);

    let list = client
        .get(format!(
            "{base}/v1/cascade_messages?cascade_channel_id__eq={channel_id}"
        ))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("list messages");
    assert_eq!(list.status(), 200);
    let body: Value = list.json().await.expect("json");
    assert_eq!(body["meta"]["total"], json!(0), "{body}");
}

#[tokio::test]
async fn on_delete_none_leaves_children() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "none_lists",
        false,
        &[FieldSpec::new("none_list_name", "string").required()],
        &[
            PermSpec::new("user", "create", &["none_list_name"]),
            PermSpec::new("user", "read", &["none_list_name"]),
            PermSpec::new("user", "delete", &[]),
        ],
    )
    .await;
    register_resource(
        pool,
        "none_items",
        false,
        &[
            FieldSpec::new("none_item_title", "string").required(),
            FieldSpec::new("none_list_id", "relation")
                .relation("none_lists")
                .on_delete("none")
                .required(),
        ],
        &[
            PermSpec::new("user", "create", &["none_item_title", "none_list_id"]),
            PermSpec::new("user", "read", &["none_item_title", "none_list_id"]),
            PermSpec::new("user", "delete", &[]),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base = spawn(state).await;
    let client = reqwest::Client::new();

    let list_id = create_row(
        &client,
        &base,
        &bearer,
        "none_lists",
        json!({ "none_list_name": "chores" }),
    )
    .await;
    let _item_id = create_row(
        &client,
        &base,
        &bearer,
        "none_items",
        json!({ "none_item_title": "sweep", "none_list_id": list_id }),
    )
    .await;

    let delete = client
        .delete(format!("{base}/v1/none_lists/{list_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("delete list");
    assert_eq!(delete.status(), 204);

    let list = client
        .get(format!("{base}/v1/none_items?none_list_id__eq={list_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("list items");
    assert_eq!(list.status(), 200);
    let body: Value = list.json().await.expect("json");
    assert_eq!(body["meta"]["total"], json!(1), "{body}");
}

#[tokio::test]
async fn on_delete_restrict_returns_409_while_children_exist() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "restrict_categories",
        false,
        &[FieldSpec::new("restrict_category_label", "string").required()],
        &[
            PermSpec::new("user", "create", &["restrict_category_label"]),
            PermSpec::new("user", "read", &["restrict_category_label"]),
            PermSpec::new("user", "delete", &[]),
        ],
    )
    .await;
    register_resource(
        pool,
        "restrict_products",
        false,
        &[
            FieldSpec::new("restrict_product_title", "string").required(),
            FieldSpec::new("restrict_category_id", "relation")
                .relation("restrict_categories")
                .on_delete("restrict")
                .required(),
        ],
        &[
            PermSpec::new("user", "create", &["restrict_product_title", "restrict_category_id"]),
            PermSpec::new("user", "read", &["restrict_product_title", "restrict_category_id"]),
            PermSpec::new("user", "delete", &[]),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);
    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base = spawn(state).await;
    let client = reqwest::Client::new();

    let category_id = create_row(
        &client,
        &base,
        &bearer,
        "restrict_categories",
        json!({ "restrict_category_label": "tools" }),
    )
    .await;
    let _product_id = create_row(
        &client,
        &base,
        &bearer,
        "restrict_products",
        json!({ "restrict_product_title": "hammer", "restrict_category_id": category_id }),
    )
    .await;

    let delete = client
        .delete(format!("{base}/v1/restrict_categories/{category_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("delete category");
    assert_eq!(delete.status(), 409);
    let body: Value = delete.json().await.expect("json");
    assert_eq!(body["errors"][0]["code"], json!("bound"), "{body}");

    let get = client
        .get(format!("{base}/v1/restrict_categories/{category_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("get category");
    assert_eq!(get.status(), 200, "restrict must leave the parent live");
}
