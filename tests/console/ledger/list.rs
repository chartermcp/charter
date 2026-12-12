use app::models::Role;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

use super::{actor, entry};

#[laravel::test]
async fn an_empty_log_says_so(app: Application) -> laravel::Result<()> {
    app.command("ledger:list")
        .await
        .assert_successful()
        .assert_error_output_contains("The ledger is empty.");

    Ok(())
}

#[laravel::test]
async fn listing_shows_recorded_changes(app: Application) -> laravel::Result<()> {
    Role::factory().state(|role, _| role.name("editor")).create().await?;

    app.command("ledger:list")
        .await
        .assert_successful()
        .assert_output_contains("role.created")
        .assert_output_contains("role:editor")
        .assert_output_contains("system")
        .assert_error_output_contains("Showing 1 of 1 entries.");

    Ok(())
}

#[laravel::test]
async fn filtering_by_action_supports_wildcards(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", None).await?;
    entry("role.deleted", "role:viewer", None).await?;
    entry("user.created", "user:ada", None).await?;

    app.command("ledger:list --action 'role.*'")
        .await
        .assert_successful()
        .assert_output_contains("role.created")
        .assert_output_contains("role.deleted")
        .assert_output_missing("user.created");

    app.command("ledger:list --action '*.deleted'")
        .await
        .assert_output_contains("role.deleted")
        .assert_output_missing("role.created");

    app.command("ledger:list --action user.created --action role.deleted")
        .await
        .assert_output_contains("user.created")
        .assert_output_contains("role.deleted")
        .assert_output_missing("role.created");

    Ok(())
}

#[laravel::test]
async fn filtering_by_actor_matches_email_or_system(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:by_ada", actor("ada@example.com", &["admin"])).await?;
    entry("role.created", "role:by_cli", None).await?;

    app.command("ledger:list --actor ADA@example.com")
        .await
        .assert_output_contains("role:by_ada")
        .assert_output_missing("role:by_cli");

    app.command("ledger:list --actor system")
        .await
        .assert_output_contains("role:by_cli")
        .assert_output_missing("role:by_ada");

    Ok(())
}

#[laravel::test]
async fn filtering_by_the_actors_role(app: Application) -> laravel::Result<()> {
    entry(
        "role.created",
        "role:by_admin",
        actor("a@example.com", &["admin", "editor"]),
    )
    .await?;
    entry("role.created", "role:by_viewer", actor("b@example.com", &["viewer"])).await?;

    app.command("ledger:list --actor-role admin")
        .await
        .assert_output_contains("role:by_admin")
        .assert_output_missing("role:by_viewer");

    Ok(())
}

#[laravel::test]
async fn filtering_by_object(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", None).await?;
    entry("user.created", "user:ada", None).await?;

    app.command("ledger:list --object role")
        .await
        .assert_output_contains("role:editor")
        .assert_output_missing("user:ada");

    app.command("ledger:list --object user:ada")
        .await
        .assert_output_contains("user:ada")
        .assert_output_missing("role:editor");

    Ok(())
}

#[laravel::test]
async fn filtering_by_a_role_finds_entries_involving_it(app: Application) -> laravel::Result<()> {
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    Role::factory().state(|role, _| role.name("viewer")).create().await?;

    app.command("ledger:list --role editor")
        .await
        .assert_successful()
        .assert_output_contains("role:editor")
        .assert_output_missing("role:viewer");

    app.command(&format!("ledger:list --role {}", editor.id))
        .await
        .assert_output_contains("role:editor");

    app.command("ledger:list --role nobody")
        .await
        .assert_failed()
        .assert_error_output_contains("no role named `nobody`");

    Ok(())
}

#[laravel::test]
async fn filtering_by_time(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:recent", None).await?;
    app.travel(3.days());
    entry("role.created", "role:later", None).await?;

    app.command("ledger:list --since 1d")
        .await
        .assert_output_contains("role:later")
        .assert_output_missing("role:recent");

    app.command("ledger:list --until 1d")
        .await
        .assert_output_contains("role:recent")
        .assert_output_missing("role:later");

    app.command("ledger:list --since soon")
        .await
        .assert_failed()
        .assert_error_output_contains("is not a time");

    Ok(())
}

#[laravel::test]
async fn searching_matches_names_and_recorded_data(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", None).await?;
    entry("role.created", "role:viewer", None).await?;

    app.command("ledger:list --search EDIT")
        .await
        .assert_output_contains("role:editor")
        .assert_output_missing("role:viewer");

    app.command("ledger:list --search 'no such thing'")
        .await
        .assert_error_output_contains("No ledger entries match these filters.");

    Ok(())
}

#[laravel::test]
async fn search_treats_wildcards_literally(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", None).await?;

    app.command("ledger:list --search '%'")
        .await
        .assert_error_output_contains("No ledger entries match these filters.");

    Ok(())
}

#[laravel::test]
async fn limit_and_order_control_what_is_shown(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:first", None).await?;
    app.travel(1.hours());
    entry("role.created", "role:second", None).await?;

    app.command("ledger:list --limit 1")
        .await
        .assert_output_contains("role:second")
        .assert_output_missing("role:first")
        .assert_error_output_contains("Showing 1 of 2 entries.");

    app.command("ledger:list --limit 1 --oldest")
        .await
        .assert_output_contains("role:first")
        .assert_output_missing("role:second");

    Ok(())
}

#[laravel::test]
async fn json_output_is_machine_readable(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", actor("ada@example.com", &["admin"])).await?;

    let result = app.command("ledger:list --json").await;
    let entries: serde_json::Value = serde_json::from_str(result.assert_successful().output())?;

    assert_eq!(entries[0]["action"], "role.created");
    assert_eq!(entries[0]["subject"]["email"], "ada@example.com");
    assert_eq!(
        entries[0]["object"],
        json!({ "type": "role", "id": "editor", "label": "editor" })
    );

    Ok(())
}

#[laravel::test]
async fn the_log_cannot_be_changed_from_the_console(app: Application) -> laravel::Result<()> {
    app.command("ledger:update").await.assert_failed();
    app.command("ledger:delete").await.assert_failed();
    app.command("ledger:create").await.assert_failed();

    Ok(())
}

#[laravel::test]
async fn following_prints_the_backlog_oldest_first(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:first", None).await?;
    app.travel(1.minutes());
    entry("role.created", "role:second", None).await?;

    let result = app.command("ledger:list --follow --polls 1 --poll-ms 10").await;
    result
        .assert_successful()
        .assert_error_output_contains("Following the ledger");

    let output = result.output();
    assert!(output.find("role:first").unwrap() < output.find("role:second").unwrap());

    Ok(())
}

#[laravel::test]
async fn following_prints_entries_written_while_it_runs(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:before", None).await?;

    let follow = app.command("ledger:list --follow --action 'role.*' --polls 20 --poll-ms 50");
    let write = async {
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        entry("role.created", "role:during", None).await?;
        entry("user.created", "user:filtered_out", None).await
    };

    let (result, written) = tokio::join!(follow, write);
    written?;

    result
        .assert_successful()
        .assert_output_contains("role:before")
        .assert_output_contains("role:during")
        .assert_output_missing("user:filtered_out");

    Ok(())
}

#[laravel::test]
async fn following_as_json_prints_one_object_per_line(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:editor", None).await?;

    let result = app.command("ledger:list --follow --json --polls 1 --poll-ms 10").await;
    let line = result.assert_successful().output().lines().next().unwrap().to_string();
    let parsed: serde_json::Value = serde_json::from_str(&line)?;

    assert_eq!(parsed["action"], "role.created");

    Ok(())
}
