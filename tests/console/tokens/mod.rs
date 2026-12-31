use app::models::{AccessToken, User};
use app::support::tokens;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_token_prints_one_that_authenticates(app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;

    let result = app.command("tokens:create ada@example.com laptop").await;

    result
        .assert_successful()
        .assert_error_output_contains("Token `laptop` issued");

    let record = AccessToken::query().first_or_fail().await?;
    let raw = result
        .output()
        .lines()
        .find(|line| line.starts_with("v4.local."))
        .expect("the token is printed once")
        .to_string();

    let principal = tokens::authenticate(&raw).await?.expect("valid token");

    assert_eq!(principal.user_id, user.id);
    assert_eq!(principal.token_id, record.id);

    Ok(())
}

#[laravel::test]
async fn revoking_a_token_stops_it_authenticating(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = tokens::issue(&user, "ci", Some(3600)).await?;

    assert!(tokens::authenticate(&issued.token).await?.is_some());

    app.command(&format!("tokens:revoke {}", issued.record.id))
        .await
        .assert_successful();

    assert!(tokens::authenticate(&issued.token).await?.is_none());

    app.command("tokens:list")
        .await
        .assert_successful()
        .assert_output_contains("revoked");

    Ok(())
}
