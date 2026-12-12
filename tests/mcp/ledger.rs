use app::models::{LedgerEntry, Role};
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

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
