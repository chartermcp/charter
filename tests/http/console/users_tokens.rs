use app::models::{AccessToken, Role, TokenStatus, User};
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};

use super::create_admin;

#[laravel::test]
async fn admin_can_manage_users_bulk_actions_and_tokens(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let writer_role = Role::factory().state(|role, _| role.name("writer")).create().await?;

    // Create user
    app.post("/console/users")
        .acting_as(&admin)
        .json(json!({
            "name": "Grace Hopper",
            "email": "grace@example.com",
            "password": "password123",
            "role_ids": [],
        }))
        .await
        .assert_redirect_to("/console/users");

    let grace = User::query()
        .filter(User::email.eq("grace@example.com"))
        .first_or_fail()
        .await?;

    // Bulk assign role
    app.post("/console/users/bulk")
        .acting_as(&admin)
        .json(json!({
            "action": "assign_role",
            "user_ids": [grace.id],
            "role_id": writer_role.id,
        }))
        .await
        .assert_redirect_to("/console/users");

    assert!(grace.has_role("writer").await?);

    // Issue token for Grace
    app.post("/console/tokens")
        .acting_as(&admin)
        .json(json!({
            "user_id": grace.id,
            "name": "grace-cli",
            "ttl_seconds": 3600,
        }))
        .await
        .assert_redirect_to("/console/tokens");

    let token = AccessToken::query()
        .filter(AccessToken::user_id.eq(grace.id))
        .first_or_fail()
        .await?;
    assert!(token.is_live());

    // View tokens page
    let tokens_page = app
        .get("/console/tokens")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(tokens_page.page().component, "console/tokens/Index");
    tokens_page.has_count("tokens", 1);

    // Bulk revoke tokens for Grace
    app.post("/console/users/bulk")
        .acting_as(&admin)
        .json(json!({
            "action": "revoke_tokens",
            "user_ids": [grace.id],
        }))
        .await
        .assert_redirect_to("/console/users");

    let revoked = AccessToken::query()
        .filter(AccessToken::id.eq(token.id))
        .first_or_fail()
        .await?;
    assert!(!revoked.is_live());

    // View users page
    let users_page = app
        .get("/console/users")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(users_page.page().component, "console/users/Index");

    Ok(())
}

#[laravel::test]
async fn updating_a_user_keeps_spaces_in_the_password(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let user = User::factory().create().await?;
    let path = format!("/console/users/{}", user.id);

    app.patch(&path)
        .acting_as(&admin)
        .json(json!({ "name": "Grace", "email": user.email, "password": " padded-secret " }))
        .await
        .assert_redirect_to("/console/users");

    let user = User::find_or_fail(user.id).await?;
    assert!(laravel::hash::check(" padded-secret ", user.password.as_ref().expect("password")).await);

    app.patch(&path)
        .acting_as(&admin)
        .json(json!({ "name": "Grace", "email": user.email, "password": "x" }))
        .await
        .assert_invalid(&["password"]);

    Ok(())
}

#[laravel::test]
async fn bulk_revocation_leaves_expired_tokens_alone(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let user_id = User::factory().create().await?.id;
    let active = AccessToken::factory()
        .state(move |token, _| token.user_id(user_id))
        .create()
        .await?;
    let expired = AccessToken::factory()
        .state(move |token, _| {
            token
                .user_id(user_id)
                .expires_at(laravel::now().timestamp().minus(1.hour()))
        })
        .create()
        .await?;

    app.post("/console/users/bulk")
        .acting_as(&admin)
        .json(json!({ "action": "revoke_tokens", "user_ids": [user_id] }))
        .await
        .assert_redirect_to("/console/users");

    assert_eq!(
        AccessToken::find_or_fail(active.id).await?.status(),
        TokenStatus::Revoked
    );
    assert_eq!(
        AccessToken::find_or_fail(expired.id).await?.status(),
        TokenStatus::Expired
    );

    Ok(())
}

#[laravel::test]
async fn profile_password_and_token_routes_are_throttled(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let attempt = json!({ "current_password": "wrong-password", "password": "new-secret-password" });

    for _ in 0..10 {
        app.put("/console/profile/password")
            .acting_as(&admin)
            .json(attempt.clone())
            .await
            .assert_invalid(&["current_password"]);
    }
    app.put("/console/profile/password")
        .acting_as(&admin)
        .json(attempt)
        .await
        .assert_too_many_requests();

    for _ in 0..10 {
        app.post("/console/profile/tokens")
            .acting_as(&admin)
            .json(json!({ "name": "cli" }))
            .await
            .assert_redirect_to("/console/profile");
    }
    app.post("/console/profile/tokens")
        .acting_as(&admin)
        .json(json!({ "name": "cli" }))
        .await
        .assert_too_many_requests();

    Ok(())
}
