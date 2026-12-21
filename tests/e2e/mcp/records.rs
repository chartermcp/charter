//! HTTP `/mcp` record tools under the same grants as `/v1`.

use serde_json::json;

use crate::support::person;

use super::{
    PASSWORD, assert_tool_failed, call_tool, imported, listed_tool_names, structured, tool_error_text, user_id,
};

#[tokio::test]
async fn admin_record_tools_cover_the_crud_lifecycle() {
    // Arrange
    let world = imported().await;
    let admin = person();
    world.create_user(&admin.name, &admin.email, PASSWORD, &["admin"]).await;
    let token = world.issue_token(&admin.email).await;
    let author_id = user_id(&world, &admin.email).await;
    world.serve().await;
    let mcp = world.mcp_http(&token);

    // Act
    let created = call_tool(
        &mcp,
        "create_record",
        json!({
            "resource": "posts",
            "attributes": {
                "title": "Launch notes",
                "body": "Ship the MCP suite.",
                "author_id": author_id,
            },
        }),
    )
    .await;
    let id = structured(&created)["data"]["id"]
        .as_str()
        .expect("created id")
        .to_string();
    let shown = call_tool(&mcp, "get_record", json!({ "resource": "posts", "id": id })).await;
    let updated = call_tool(
        &mcp,
        "update_record",
        json!({
            "resource": "posts",
            "id": id,
            "attributes": { "title": "Launch notes, revised" },
        }),
    )
    .await;
    let listed = call_tool(&mcp, "list_records", json!({ "resource": "posts" })).await;
    let deleted = call_tool(&mcp, "delete_record", json!({ "resource": "posts", "id": id })).await;
    let gone = call_tool(&mcp, "get_record", json!({ "resource": "posts", "id": id })).await;

    // Assert
    assert_eq!(structured(&created)["data"]["attributes"]["title"], "Launch notes");
    assert_eq!(structured(&shown)["data"]["attributes"]["title"], "Launch notes");
    assert_eq!(
        structured(&updated)["data"]["attributes"]["title"],
        "Launch notes, revised"
    );
    assert_eq!(structured(&listed)["meta"]["total"], 1);
    structured(&deleted);
    assert_tool_failed(&gone);
    assert!(
        tool_error_text(&gone).contains("No posts record matched that id"),
        "deleted record should disappear, got {gone}"
    );
}

#[tokio::test]
async fn member_without_create_cannot_create_a_record() {
    // Arrange
    let world = imported().await;
    let admin = person();
    let viewer = person();
    world.create_user(&admin.name, &admin.email, PASSWORD, &["admin"]).await;
    world
        .create_user(&viewer.name, &viewer.email, PASSWORD, &["viewer"])
        .await;
    let admin_token = world.issue_token(&admin.email).await;
    let viewer_token = world.issue_token(&viewer.email).await;
    let author_id = user_id(&world, &admin.email).await;
    world.serve().await;
    let viewer_mcp = world.mcp_http(&viewer_token);
    let admin_mcp = world.mcp_http(&admin_token);

    // Act
    let listed_tools = viewer_mcp.rpc_json("tools/list", json!({})).await;
    let names = listed_tool_names(&listed_tools);
    let created = call_tool(
        &viewer_mcp,
        "create_record",
        json!({
            "resource": "posts",
            "attributes": {
                "title": "Should not land",
                "body": "Viewer cannot create.",
                "author_id": author_id,
            },
        }),
    )
    .await;
    let remaining = call_tool(&admin_mcp, "list_records", json!({ "resource": "posts" })).await;

    // Assert
    assert!(
        !names.iter().any(|name| name == "create_record"),
        "viewer has no create grant, so create_record should not be offered, got {names:?}"
    );
    assert_tool_failed(&created);
    assert_eq!(
        structured(&remaining)["meta"]["total"],
        0,
        "refused create must not write a row, got {remaining}"
    );
}

#[tokio::test]
async fn author_filters_hide_another_users_records() {
    // Arrange
    let world = imported().await;
    let first = person();
    let second = person();
    world
        .create_user(&first.name, &first.email, PASSWORD, &["author"])
        .await;
    world
        .create_user(&second.name, &second.email, PASSWORD, &["author"])
        .await;
    let first_token = world.issue_token(&first.email).await;
    let second_token = world.issue_token(&second.email).await;
    let first_id = user_id(&world, &first.email).await;
    let second_id = user_id(&world, &second.email).await;
    world.serve().await;
    let first_mcp = world.mcp_http(&first_token);
    let second_mcp = world.mcp_http(&second_token);

    let first_created = call_tool(
        &first_mcp,
        "create_record",
        json!({
            "resource": "posts",
            "attributes": {
                "title": "First author's draft",
                "body": "Owned by the first author.",
                "status": "draft",
                "published": false,
                "author_id": first_id,
            },
        }),
    )
    .await;
    let second_created = call_tool(
        &second_mcp,
        "create_record",
        json!({
            "resource": "posts",
            "attributes": {
                "title": "Second author's draft",
                "body": "Owned by the second author.",
                "status": "draft",
                "published": false,
                "author_id": second_id,
            },
        }),
    )
    .await;
    let first_record = structured(&first_created)["data"]["id"]
        .as_str()
        .expect("first id")
        .to_string();
    let second_record = structured(&second_created)["data"]["id"]
        .as_str()
        .expect("second id")
        .to_string();

    // Act
    let first_listed = call_tool(&first_mcp, "list_records", json!({ "resource": "posts" })).await;
    let own = call_tool(
        &first_mcp,
        "get_record",
        json!({ "resource": "posts", "id": first_record }),
    )
    .await;
    let hidden = call_tool(
        &first_mcp,
        "get_record",
        json!({ "resource": "posts", "id": second_record }),
    )
    .await;

    // Assert
    let page = structured(&first_listed);
    assert_eq!(page["meta"]["total"], 1, "author should only see their rows: {page}");
    assert_eq!(page["data"][0]["attributes"]["title"], "First author's draft");
    assert_eq!(structured(&own)["data"]["attributes"]["title"], "First author's draft");
    assert_tool_failed(&hidden);
    assert!(
        tool_error_text(&hidden).contains("No posts record matched that id"),
        "another author's record should look missing, got {hidden}"
    );
}
