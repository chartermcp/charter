use app::actions::users::{self, UserError};
use app::models::{AccessToken, LedgerEntry, User};
use app::support::tokens;
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};

fn with_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .create()
}

fn with_sso() -> Application {
    app::testing::configure().with_env("CHARTER_AUTH_MODE", "sso").create()
}

fn with_short_ttl() -> Application {
    app::testing::configure().with_env("CHARTER_TOKEN_TTL", "600").create()
}

fn behind_proxy() -> Application {
    app::testing::configure()
        .with_env("CHARTER_TRUSTED_PROXIES", "10.0.0.0/8, 192.168.1.1")
        .create()
}

async fn ledger_entry(action: &str) -> laravel::Result<LedgerEntry> {
    LedgerEntry::query()
        .filter(LedgerEntry::action.eq(action))
        .first_or_fail()
        .await
}

#[laravel::test]
async fn closed_signup_is_hidden_before_the_email_is_checked(app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;

    // Act & Assert
    app.post("/register")
        .form([
            ("name", "Ada"),
            ("email", user.email.as_str()),
            ("password", "correct-horse"),
        ])
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = with_signup)]
async fn register_refusals_are_form_errors(app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;

    // Act & Assert
    app.post("/register")
        .form([
            ("name", "Ada"),
            ("email", user.email.as_str()),
            ("password", "correct-horse"),
        ])
        .await
        .assert_invalid(&["email"]);

    app.post("/register")
        .form([("name", "Ada"), ("email", "ada@example.com"), ("password", "x")])
        .await
        .assert_invalid(&["password"]);

    Ok(())
}

#[laravel::test(app = with_signup)]
async fn registering_is_attributed_to_the_new_user(app: Application) -> laravel::Result<()> {
    // Act
    app.post("/register")
        .form([
            ("name", "Ada"),
            ("email", "ada@example.com"),
            ("password", "correct-horse"),
        ])
        .await
        .assert_redirect_to("/account");

    // Assert
    let user = User::query()
        .filter(User::email.eq("ada@example.com"))
        .first_or_fail()
        .await?;
    let entry = ledger_entry("user.created").await?;
    assert_eq!(entry.source(), "api");
    assert_eq!(entry.actor_label(), "ada@example.com");
    assert!(
        entry
            .subject
            .expect("subject")
            .to_string()
            .contains(&user.id.to_string())
    );

    Ok(())
}

#[laravel::test]
async fn account_refusals_are_form_errors(app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;
    let other = User::factory().create().await?;

    // Act & Assert
    app.patch("/account")
        .acting_as(&user)
        .form([("name", "Ada"), ("email", other.email.as_str())])
        .await
        .assert_invalid(&["email"]);

    app.put("/account/password")
        .acting_as(&user)
        .form([("current_password", "wrong-password"), ("password", "brand-new-pass")])
        .await
        .assert_invalid(&["current_password"]);

    app.put("/account/password")
        .acting_as(&user)
        .form([("current_password", "password"), ("password", "x")])
        .await
        .assert_invalid(&["password"]);

    Ok(())
}

#[laravel::test(app = with_sso)]
async fn changing_a_password_needs_password_mode(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut user = User::factory().create().await?;

    // Act
    let error = users::change_password(&mut user, "password", "brand-new-pass")
        .await
        .expect_err("refused in sso mode");

    // Assert
    assert!(matches!(
        error.downcast_ref::<UserError>(),
        Some(UserError::PasswordAuthDisabled)
    ));

    app.put("/account/password")
        .acting_as(&user)
        .form([("current_password", "password"), ("password", "brand-new-pass")])
        .await
        .assert_invalid(&["password"]);

    Ok(())
}

#[laravel::test]
async fn account_writes_are_attributed_to_the_user(app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;

    // Act
    app.patch("/account")
        .acting_as(&user)
        .form([("name", "Renamed"), ("email", user.email.as_str())])
        .await
        .assert_redirect_to("/account");

    // Assert
    let entry = ledger_entry("user.updated").await?;
    assert_eq!(entry.source(), "api");
    assert_eq!(entry.actor_label(), user.email);

    Ok(())
}

#[laravel::test]
async fn password_changes_and_token_issuing_are_throttled_separately(app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;
    let token = tokens::issue(&user, "ci", Some(3600)).await?.token;
    let attempt = [("current_password", "wrong-password"), ("password", "brand-new-pass")];

    // Act & Assert
    for _ in 0..10 {
        app.put("/account/password")
            .acting_as(&user)
            .form(attempt)
            .await
            .assert_invalid(&["current_password"]);
    }
    app.put("/account/password")
        .acting_as(&user)
        .form(attempt)
        .await
        .assert_too_many_requests();

    for _ in 0..10 {
        app.post("/account/tokens")
            .acting_as(&user)
            .form([("name", "laptop")])
            .await
            .assert_ok();
    }
    app.post("/api/auth/token/session")
        .acting_as(&user)
        .json(json!({ "name": "laptop" }))
        .await
        .assert_too_many_requests();

    let body = json!({ "current_password": "wrong-password", "password": "brand-new-pass" });
    for _ in 0..10 {
        app.put("/api/user/password")
            .token(&token)
            .json(body.clone())
            .await
            .assert_unprocessable();
    }
    app.put("/api/user/password")
        .token(&token)
        .json(body)
        .await
        .assert_too_many_requests();

    Ok(())
}

#[laravel::test(app = with_short_ttl)]
async fn tokens_default_to_the_configured_lifetime(_app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;
    let now = laravel::now().timestamp();

    // Act
    let issued = tokens::issue(&user, "ci", None).await?;

    // Assert
    assert!(issued.record.expires_at > now.plus(590.seconds()));
    assert!(issued.record.expires_at < now.plus(660.seconds()));

    Ok(())
}

#[laravel::test]
async fn invalid_lifetimes_store_no_token(_app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;

    // Act
    for ttl in [0, -5, i64::MAX] {
        assert!(tokens::issue(&user, "ci", Some(ttl)).await.is_err());
    }

    // Assert
    assert_eq!(AccessToken::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn every_bearer_refusal_carries_a_challenge(app: Application) -> laravel::Result<()> {
    // Act & Assert
    for path in ["/api/user", "/v1", "/v1/auth_users", "/v1/posts"] {
        app.get(path)
            .await
            .assert_unauthorized()
            .assert_header("www-authenticate", "Bearer");
        app.get(path)
            .token("forged")
            .await
            .assert_unauthorized()
            .assert_header("www-authenticate", "Bearer");
    }

    app.delete("/api/auth/token")
        .await
        .assert_unauthorized()
        .assert_header("www-authenticate", "Bearer");

    Ok(())
}

async fn exhaust_login_attempts(app: &Application) {
    for _ in 0..10 {
        app.post("/api/auth/token")
            .with_ip([10, 0, 0, 1])
            .header("x-forwarded-for", "203.0.113.1")
            .json(json!({}))
            .await
            .assert_unprocessable();
    }
}

#[laravel::test(app = behind_proxy)]
async fn trusted_proxies_give_each_client_its_own_limit(app: Application) -> laravel::Result<()> {
    // Arrange
    exhaust_login_attempts(&app).await;

    // Act & Assert
    app.post("/api/auth/token")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.1")
        .json(json!({}))
        .await
        .assert_too_many_requests();
    app.post("/api/auth/token")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.2")
        .json(json!({}))
        .await
        .assert_unprocessable();

    Ok(())
}

#[laravel::test]
async fn forwarded_headers_are_ignored_by_default(app: Application) -> laravel::Result<()> {
    // Arrange
    exhaust_login_attempts(&app).await;

    // Act & Assert
    app.post("/api/auth/token")
        .with_ip([10, 0, 0, 1])
        .header("x-forwarded-for", "203.0.113.2")
        .json(json!({}))
        .await
        .assert_too_many_requests();

    Ok(())
}
