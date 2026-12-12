use app::models::{Role, User};
use laravel::model::update;
use laravel::testing::prelude::*;

use super::entry;

#[laravel::test]
async fn history_lists_everything_that_happened_to_a_record(app: Application) -> laravel::Result<()> {
    let mut editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    Role::factory().state(|role, _| role.name("viewer")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;

    user.assign_role(&editor).await?;
    update!(editor {
        description: Some("Writes".to_string())
    })
    .await?;

    app.command("ledger:history role:editor")
        .await
        .assert_successful()
        .assert_output_contains("role.created")
        .assert_output_contains("role.assigned")
        .assert_output_contains("role.updated")
        .assert_output_missing("role:viewer")
        .assert_error_output_contains("3 ledger entries involving role:editor");

    Ok(())
}

#[laravel::test]
async fn history_includes_entries_where_the_record_is_the_other_side(app: Application) -> laravel::Result<()> {
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    user.assign_role(&editor).await?;

    app.command("ledger:history user:ada@example.com")
        .await
        .assert_successful()
        .assert_output_contains("user.created")
        .assert_output_contains("role.assigned");

    Ok(())
}

#[laravel::test]
async fn history_needs_a_known_unambiguous_record(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:shared", None).await?;
    entry("user.created", "user:shared", None).await?;

    app.command("ledger:history ghost")
        .await
        .assert_failed()
        .assert_error_output_contains("no ledger entries found for `ghost`");

    app.command("ledger:history shared")
        .await
        .assert_failed()
        .assert_error_output_contains("matches more than one record");

    app.command("ledger:history role:shared")
        .await
        .assert_successful()
        .assert_output_contains("role.created")
        .assert_output_missing("user.created");

    Ok(())
}
