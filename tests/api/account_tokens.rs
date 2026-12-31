use app::models::{AccessToken, User};
use app::support::tokens;
use laravel::testing::prelude::*;

#[laravel::test]
async fn account_lists_the_users_live_tokens(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let other = User::factory().create().await?;

    let mine = tokens::issue(&user, "laptop", Some(3600)).await?;
    let _theirs = tokens::issue(&other, "other", Some(3600)).await?;
    let revoked = tokens::issue(&user, "old", Some(3600)).await?;
    tokens::revoke(revoked.record.id).await?;

    app.get("/account")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("account/Show")
        .has_count("tokens", 1)
        .equals("tokens.0.id", mine.record.id.to_string())
        .equals("tokens.0.name", "laptop")
        .equals("tokens.0.status", "active");

    Ok(())
}

#[laravel::test]
async fn users_can_create_an_account_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let response = app
        .post("/account/tokens")
        .acting_as(&user)
        .form([("name", "ci")])
        .await;

    response
        .assert_ok()
        .assert_inertia()
        .component("account/Show")
        .has("issuedToken")
        .has_count("tokens", 1)
        .equals("tokens.0.name", "ci");

    assert_eq!(
        AccessToken::query()
            .filter(AccessToken::user_id.eq(user.id) & AccessToken::revoked_at.is_null())
            .count()
            .await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn users_can_revoke_their_own_account_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = tokens::issue(&user, "laptop", Some(3600)).await?;

    app.delete(format!("/account/tokens/{}", issued.record.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/account");

    let token = AccessToken::query()
        .filter(AccessToken::id.eq(issued.record.id))
        .first_or_fail()
        .await?;
    assert!(token.revoked_at.is_some());

    app.get("/account")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("tokens", 0);

    Ok(())
}

#[laravel::test]
async fn users_cannot_revoke_someone_elses_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let other = User::factory().create().await?;
    let issued = tokens::issue(&other, "secret", Some(3600)).await?;

    app.delete(format!("/account/tokens/{}", issued.record.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    let token = AccessToken::query()
        .filter(AccessToken::id.eq(issued.record.id))
        .first_or_fail()
        .await?;
    assert!(token.revoked_at.is_none());

    Ok(())
}
