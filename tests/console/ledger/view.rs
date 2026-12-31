use app::models::LedgerEntry;
use laravel::testing::prelude::*;
use serde_json::json;

use super::{actor, entry};

#[laravel::test]
async fn viewing_an_entry_by_id_prefix_shows_everything(app: Application) -> laravel::Result<()> {
    let recorded = LedgerEntry::factory()
        .state(|entry, _| {
            entry
                .action("role.updated")
                .subject(actor("ada@example.com", &["admin"]))
                .object(Some(json!({ "type": "role", "id": "r1", "label": "editor" })))
                .scope(Some(json!({ "role_id": "r1" })))
                .data(json!({ "changes": { "name": { "old": "writer", "new": "editor" } } }))
        })
        .create()
        .await?;
    let prefix = recorded.id.to_string()[..8].to_string();

    app.command(&format!("ledger:view {prefix}"))
        .await
        .assert_successful()
        .assert_output_contains("role.updated")
        .assert_output_contains("ada@example.com (roles: admin)")
        .assert_output_contains("role:editor (id: r1)")
        .assert_output_contains("role_id=r1")
        .assert_output_contains("writer")
        .assert_output_contains("editor");

    Ok(())
}

#[laravel::test]
async fn viewing_as_json_prints_the_raw_entry(app: Application) -> laravel::Result<()> {
    let recorded = entry("role.created", "role:editor", None).await?;

    let result = app.command(&format!("ledger:view {} --json", recorded.id)).await;
    let json: serde_json::Value = serde_json::from_str(result.assert_successful().output())?;

    assert_eq!(json["id"], recorded.id.to_string());
    assert_eq!(json["action"], "role.created");

    Ok(())
}

#[laravel::test]
async fn an_unknown_prefix_fails(app: Application) -> laravel::Result<()> {
    app.command("ledger:view ffffffff")
        .await
        .assert_failed()
        .assert_error_output_contains("no ledger entry starts with `ffffffff`");

    app.command("ledger:view not-an-id!")
        .await
        .assert_failed()
        .assert_error_output_contains("is not a ledger entry id");

    Ok(())
}

#[laravel::test]
async fn an_ambiguous_prefix_asks_for_more_characters(app: Application) -> laravel::Result<()> {
    let one = entry("role.created", "role:one", None).await?.id.to_string();
    let two = entry("role.created", "role:two", None).await?.id.to_string();
    let shared = one
        .chars()
        .zip(two.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a)
        .collect::<String>();
    assert!(!shared.is_empty(), "ids share no prefix");

    app.command(&format!("ledger:view {shared}"))
        .await
        .assert_failed()
        .assert_error_output_contains("more than one ledger entry");

    Ok(())
}

#[laravel::test]
async fn viewing_an_update_without_changes_shows_its_attributes(app: Application) -> laravel::Result<()> {
    let recorded = LedgerEntry::factory()
        .state(|entry, _| {
            entry.action("record.updated").data(json!({
                "resource": "posts",
                "attributes": { "title": "unchanged title" },
                "changes": {},
            }))
        })
        .create()
        .await?;

    app.command(&format!("ledger:view {}", recorded.id))
        .await
        .assert_successful()
        .assert_output_contains("unchanged title");

    Ok(())
}
