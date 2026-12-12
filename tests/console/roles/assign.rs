use app::models::{Role, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn assigning_a_role_to_a_user_persists_membership(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory().create().await?;

    app.command(&format!("roles:assign {} {}", role.id, user.id))
        .expects_confirmation(
            format!("Assign role `{}` to user {} ({})?", role.name, user.email, user.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Assigned role");

    assert!(user.has_role("editor").await?);

    Ok(())
}
