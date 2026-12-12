use app::models::{Role, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_users_prints_their_details_and_roles(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    user.assign_role(&role).await?;

    app.command("users:list")
        .await
        .assert_successful()
        .assert_output_contains("ada@example.com")
        .assert_output_contains(&user.name)
        .assert_output_contains("editor");

    Ok(())
}

#[laravel::test]
async fn listing_users_with_none_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("users:list")
        .expects_confirmation("Create a new user?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No users found.");

    Ok(())
}
