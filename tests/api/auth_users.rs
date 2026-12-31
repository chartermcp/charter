use app::models::User;
use app::support::tokens;
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_auth_users_requires_a_token(app: Application) {
    app.get("/v1/auth_users").await.assert_unauthorized();
    app.get("/v1/auth_users").token("garbage").await.assert_unauthorized();
}

#[laravel::test]
async fn a_token_can_list_auth_users_for_relation_pickers(app: Application) -> laravel::Result<()> {
    let ada = User::factory()
        .state(|user, _| user.name("Ada Lovelace").email("ada@example.com"))
        .create()
        .await?;
    let token = tokens::issue(&ada, "docs", Some(3600)).await?.token;

    let response = app.get("/v1/auth_users?_limit=100").token(&token).await;
    response
        .assert_ok()
        .assert_header("content-type", "application/vnd.api+json");

    let body = response.json();
    let rows = body["data"].as_array().expect("data");
    assert!(
        rows.iter().any(|row| {
            row["id"] == ada.id.to_string()
                && row["type"] == "auth_users"
                && row["attributes"]["name"] == "Ada Lovelace"
                && row["attributes"]["email"] == "ada@example.com"
                && row["attributes"].get("password").is_none()
        }),
        "{body}"
    );

    Ok(())
}
