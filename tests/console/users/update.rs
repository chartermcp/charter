use app::models::{Role, User};
use laravel::hash;
use laravel::testing::prelude::*;

#[laravel::test]
async fn updating_a_user_changes_details_and_syncs_roles(app: Application) -> laravel::Result<()> {
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let viewer = Role::factory().state(|role, _| role.name("viewer")).create().await?;
    let user = User::factory().create().await?;
    user.assign_role(&editor).await?;

    app.command(&format!("users:update {}", user.id))
        .expects_question("Name of the user", "Ada Lovelace")
        .expects_question("Email address", "Ada.New@Example.com")
        .expects_confirmation("Change the password?", true)
        .expects_password("Password", "brand-new-pass")
        .expects_password("Confirm password", "brand-new-pass")
        .expects_multiselect("Roles", [viewer.id])
        .expects_confirmation("Update user `ada.new@example.com`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("updated successfully");

    let user = User::query().filter(User::id.eq(user.id)).first_or_fail().await?;

    assert_eq!(user.name, "Ada Lovelace");
    assert_eq!(user.email, "ada.new@example.com");
    assert!(hash::check("brand-new-pass", user.password.as_ref().unwrap()).await);
    assert!(user.has_role("viewer").await?);
    assert!(!user.has_role("editor").await?);

    Ok(())
}

#[laravel::test]
async fn updating_a_user_may_keep_their_own_email_and_password(app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;

    app.command(&format!("users:update {}", user.id))
        .expects_question("Name of the user", "Renamed")
        .expects_question("Email address", "ada@example.com")
        .expects_confirmation("Change the password?", false)
        .expects_confirmation("Create a new role?", false)
        .expects_confirmation("Update user `ada@example.com`?", true)
        .await
        .assert_successful();

    let updated = User::query().filter(User::id.eq(user.id)).first_or_fail().await?;

    assert_eq!(updated.name, "Renamed");
    assert!(hash::check("password", updated.password.as_ref().unwrap()).await);

    Ok(())
}

#[laravel::test]
async fn updating_rejects_a_malformed_id(app: Application) -> laravel::Result<()> {
    app.command("users:update abc").await.assert_failed();

    Ok(())
}

#[laravel::test]
async fn updating_a_missing_user_fails(app: Application) -> laravel::Result<()> {
    app.command("users:update 00000000-0000-7000-8000-000000000000")
        .await
        .assert_failed();

    Ok(())
}
