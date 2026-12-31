use app::models::{LedgerEntry, Role};
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;
use super::connect_as;
use super::records::{grant_everything, resources, user_with_role};

#[laravel::test]
async fn writes_made_through_a_tool_are_recorded_with_the_mcp_source(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    client
        .call("roles_create", json!({ "name": "editor" }))
        .await
        .assert_ok();

    // Assert
    let entry = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("role.created"))
        .first_or_fail()
        .await?;

    assert_eq!(entry.context["source"], "mcp");
    assert_eq!(entry.object.as_ref().unwrap()["label"], "editor");

    Ok(())
}

#[laravel::test]
async fn link_changes_are_recorded_too(_app: Application) -> laravel::Result<()> {
    // Arrange
    Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = app::models::User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call("roles_assign", json!({ "role": "editor", "user": user.id.to_string() }))
        .await
        .assert_ok();

    // Assert
    let entry = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("role.assigned"))
        .first_or_fail()
        .await?;
    assert_eq!(entry.context["source"], "mcp");

    Ok(())
}

#[laravel::test]
async fn the_ledger_can_be_searched_viewed_and_summarized(_app: Application) -> laravel::Result<()> {
    // Act
    let client = connect().await;
    client
        .call("roles_create", json!({ "name": "editor" }))
        .await
        .assert_ok();
    client
        .call("roles_create", json!({ "name": "writer" }))
        .await
        .assert_ok();

    let list = client
        .call(
            "ledger_list",
            json!({ "action": ["role.*"], "source": "mcp", "limit": 1 }),
        )
        .await;
    assert_eq!(list.assert_ok()["total"], 2);
    assert_eq!(list.value["count"], 1);

    let id = list.value["entries"][0]["id"].as_str().unwrap();
    let view = client.call("ledger_view", json!({ "id": id })).await;
    assert_eq!(view.assert_ok()["entry"]["id"], id);

    let history = client.call("ledger_history", json!({ "object": "role:editor" })).await;
    assert_eq!(history.assert_ok()["record"]["label"], "editor");
    assert_eq!(history.value["count"], 1);

    let summary = client.call("ledger_summary", json!({ "since": "1d" })).await;
    assert_eq!(summary.assert_ok()["total"], 2);
    assert_eq!(summary.value["actions"][0]["label"], "role.created");

    client
        .call("ledger_list", json!({ "since": "yesterday-ish" }))
        .await
        .assert_error_contains("is not a time");
    client
        .call("ledger_view", json!({ "id": "not hex" }))
        .await
        .assert_error_contains("is not a ledger entry id");

    Ok(())
}

async fn record_entries(action: &str) -> laravel::Result<Vec<LedgerEntry>> {
    LedgerEntry::query().filter(LedgerEntry::action.eq(action)).get().await
}

#[laravel::test]
async fn creating_updating_and_deleting_a_record_appends_mcp_ledger_rows(app: Application) -> laravel::Result<()> {
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    let created = client
        .call(
            "create_record",
            json!({ "resource": "posts", "attributes": { "title": "Hello", "views": 3 } }),
        )
        .await;
    let id = created.assert_ok()["data"]["id"].as_str().expect("id").to_string();

    let created_entry = record_entries("record.created").await?;
    assert_eq!(created_entry.len(), 1);
    assert_eq!(created_entry[0].context["source"], "mcp");
    assert_eq!(created_entry[0].object.as_ref().unwrap()["id"], id);
    assert_eq!(created_entry[0].object.as_ref().unwrap()["label"], "posts");
    assert_eq!(created_entry[0].data["attributes"]["title"], "Hello");
    assert_eq!(created_entry[0].subject.as_ref().unwrap()["id"], user.id.to_string());

    client
        .call(
            "update_record",
            json!({ "resource": "posts", "id": id, "attributes": { "views": 4 } }),
        )
        .await
        .assert_ok();

    let updated_entry = record_entries("record.updated").await?;
    assert_eq!(updated_entry.len(), 1);
    assert_eq!(updated_entry[0].context["source"], "mcp");
    assert_eq!(updated_entry[0].data["attributes"]["views"], 4);
    assert_eq!(
        updated_entry[0].data["changes"],
        json!({ "views": { "old": 3, "new": 4 } })
    );
    assert_eq!(updated_entry[0].subject.as_ref().unwrap()["id"], user.id.to_string());

    client
        .call("delete_record", json!({ "resource": "posts", "id": id }))
        .await
        .assert_ok();

    let deleted_entry = record_entries("record.deleted").await?;
    assert_eq!(deleted_entry.len(), 1);
    assert_eq!(deleted_entry[0].context["source"], "mcp");
    assert_eq!(deleted_entry[0].object.as_ref().unwrap()["id"], id);
    assert_eq!(deleted_entry[0].data["attributes"]["title"], "Hello");
    assert_eq!(deleted_entry[0].subject.as_ref().unwrap()["id"], user.id.to_string());

    Ok(())
}

#[laravel::test]
async fn a_rejected_mcp_write_does_not_append_a_ledger_row(app: Application) -> laravel::Result<()> {
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    client
        .call(
            "create_record",
            json!({ "resource": "posts", "attributes": { "views": 3 } }),
        )
        .await
        .assert_error();

    assert!(record_entries("record.created").await?.is_empty());
    assert!(record_entries("record.updated").await?.is_empty());
    assert!(record_entries("record.deleted").await?.is_empty());

    Ok(())
}
