use app::models::{User, normalize_email, validate_user_email, validate_user_name, validate_user_password};
use laravel::testing::prelude::*;

#[laravel::test]
fn names_must_be_present_short_and_printable() {
    assert!(validate_user_name("Ada Lovelace").is_ok());
    assert!(validate_user_name("   ").is_err());
    assert!(validate_user_name(&"a".repeat(256)).is_err());
    assert!(validate_user_name("bad\u{7}name").is_err());
}

#[laravel::test]
fn emails_are_trimmed_and_lowercased() {
    assert_eq!(normalize_email("  Ada@Example.COM "), "ada@example.com");
}

#[laravel::test]
fn emails_must_be_well_formed() {
    assert!(validate_user_email("ada@example.com").is_ok());

    for email in [
        "",
        "ada",
        "ada@",
        "@example.com",
        "ada@example",
        "a@@example.com",
        "a da@example.com",
        "ada@.com",
    ] {
        assert!(validate_user_email(email).is_err(), "{email} should be rejected");
    }

    assert!(validate_user_email(&format!("{}@example.com", "a".repeat(250))).is_err());
}

#[laravel::test]
fn passwords_must_be_between_8_and_128_characters() {
    assert!(validate_user_password("1234567").is_err());
    assert!(validate_user_password("12345678").is_ok());
    assert!(validate_user_password(&"a".repeat(128)).is_ok());
    assert!(validate_user_password(&"a".repeat(129)).is_err());
}

#[laravel::test]
async fn taken_emails_exclude_the_given_user(_app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("Ada@Example.com"))
        .create()
        .await?;

    assert!(User::taken_emails(None).await?.contains("ada@example.com"));
    assert!(!User::taken_emails(Some(user.id)).await?.contains("ada@example.com"));
    assert!(User::ensure_email_available("ada@example.com", None).await.is_err());
    assert!(
        User::ensure_email_available("ada@example.com", Some(user.id))
            .await
            .is_ok()
    );

    Ok(())
}
