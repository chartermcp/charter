use app::models::{Role, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn viewing_a_user_shows_their_details_and_roles(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;

    app.command(&format!("users:view {}", user.id))
        .await
        .assert_successful()
        .assert_output_contains(&user.email)
        .assert_output_contains("editor");

    Ok(())
}

#[laravel::test]
async fn viewing_a_user_without_roles_says_so(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.command(&format!("users:view {}", user.id))
        .await
        .assert_successful()
        .assert_output_contains("No roles assigned to this user.");

    Ok(())
}

#[laravel::test]
async fn viewing_rejects_a_non_numeric_id(app: Application) -> laravel::Result<()> {
    app.command("users:view abc").await.assert_failed();

    Ok(())
}
