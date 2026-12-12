use laravel::testing::prelude::*;
use laravel::time::ToSpan;

use super::{actor, entry};

#[laravel::test]
async fn the_summary_counts_by_action_actor_and_day(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:a", actor("ada@example.com", &[])).await?;
    entry("role.created", "role:b", actor("ada@example.com", &[])).await?;
    entry("user.deleted", "user:c", None).await?;

    app.command("ledger:summary")
        .await
        .assert_successful()
        .assert_error_output_contains("3 ledger entries since")
        .assert_output_contains("role.created")
        .assert_output_contains("user.deleted")
        .assert_output_contains("ada@example.com")
        .assert_output_contains("system");

    Ok(())
}

#[laravel::test]
async fn the_summary_respects_the_time_range(app: Application) -> laravel::Result<()> {
    entry("role.created", "role:old", None).await?;
    app.travel(10.days());

    app.command("ledger:summary --since 7d")
        .await
        .assert_successful()
        .assert_error_output_contains("No ledger entries in that time range.");

    app.command("ledger:summary --since 30d")
        .await
        .assert_error_output_contains("1 ledger entries since");

    Ok(())
}
