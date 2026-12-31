//! Creating and changing users and the roles they hold.

use laravel::auth::{RememberToken, social};
use laravel::model::{create, update};
use laravel::str::{Uuid, uuid7};
use laravel::{db, hash};
use thiserror::Error;

use crate::config::charter::AuthMode;
use crate::models::{
    AccessToken, Role, User, normalize_email, validate_user_email, validate_user_name, validate_user_password,
};
use crate::support::{auth_gates, ledger, tokens};

/// Refusals from user actions. Display text stays stable for CLI, MCP and the API.
#[derive(Debug, Error)]
pub enum UserError {
    #[error("{0}")]
    InvalidName(String),
    #[error("{0}")]
    InvalidEmail(String),
    #[error("{0}")]
    InvalidPassword(String),
    #[error("email `{email}` is already taken")]
    EmailTaken { email: String },
    #[error("password authentication is disabled")]
    PasswordAuthDisabled,
    #[error("{0}")]
    InvalidAuthMode(String),
    #[error("signups are disabled")]
    SignupDisabled,
    #[error("{0}")]
    DefaultRoleUnavailable(String),
    #[error("account has no password")]
    NoPassword,
    #[error("current password is incorrect")]
    IncorrectPassword,
}

impl UserError {
    /// The input field this refusal is about, when the user can correct it.
    pub fn field(&self) -> Option<&'static str> {
        match self {
            Self::InvalidName(_) => Some("name"),
            Self::InvalidEmail(_) | Self::EmailTaken { .. } => Some("email"),
            Self::InvalidPassword(_) | Self::PasswordAuthDisabled => Some("password"),
            Self::NoPassword | Self::IncorrectPassword => Some("current_password"),
            Self::InvalidAuthMode(_) | Self::SignupDisabled | Self::DefaultRoleUnavailable(_) => None,
        }
    }
}

/// Fields left as `None` are not changed.
#[derive(Clone, Debug, Default)]
pub struct UserChanges {
    pub name: Option<String>,
    pub email: Option<String>,
    pub password: Option<String>,
    pub roles: Option<Vec<Uuid>>,
}

pub async fn create(name: &str, email: &str, password: &str, roles: &[Role]) -> laravel::Result<User> {
    let email = checked_new_user(name, email, password).await?;

    insert(uuid7(), name, &email, password, roles).await
}

/// Self-service signup. The new user gets the default role and is the actor of their own creation.
pub async fn register(name: &str, email: &str, password: &str) -> laravel::Result<User> {
    ensure_signup_allowed()?;
    let email = checked_new_user(name, email, password).await?;
    let roles = auth_gates::charter()
        .resolve_default_roles()
        .await
        .map_err(|error| UserError::DefaultRoleUnavailable(error.to_string()))?;

    let id = uuid7();
    ledger::acting_as_user(id, &email, &roles);

    insert(id, name, &email, password, &roles).await
}

pub fn ensure_password_auth() -> Result<(), UserError> {
    match auth_gates::charter().auth_mode() {
        Ok(AuthMode::Password) => Ok(()),
        Ok(AuthMode::Sso) => Err(UserError::PasswordAuthDisabled),
        Err(error) => Err(UserError::InvalidAuthMode(error.to_string())),
    }
}

pub fn ensure_signup_allowed() -> Result<(), UserError> {
    ensure_password_auth()?;

    if auth_gates::charter().allows_signup() {
        Ok(())
    } else {
        Err(UserError::SignupDisabled)
    }
}

/// Returns the normalized email.
async fn checked_new_user(name: &str, email: &str, password: &str) -> laravel::Result<String> {
    validate_user_name(name).map_err(UserError::InvalidName)?;
    let email = normalize_email(email);
    validate_user_email(&email).map_err(UserError::InvalidEmail)?;
    validate_user_password(password).map_err(UserError::InvalidPassword)?;
    User::ensure_email_available(&email, None).await?;

    Ok(email)
}

async fn insert(id: Uuid, name: &str, email: &str, password: &str, roles: &[Role]) -> laravel::Result<User> {
    let user = create!(User {
        id: id,
        name: name.trim().to_string(),
        email: email,
        password: password,
    })
    .await?;

    for role in roles {
        user.assign_role(role).await?;
    }

    Ok(user)
}

/// Creates or links a user from a social profile. Returns `None` when the email is unverified
/// or when signups are disabled and no existing account can be linked.
pub async fn find_or_create_from_social(profile: &social::User) -> laravel::Result<Option<User>> {
    let linked = User::query()
        .filter(User::provider.eq(&profile.provider) & User::provider_id.eq(&profile.id))
        .first()
        .await?;

    if linked.is_some() {
        return Ok(linked);
    }

    let Some(email) = profile.verified_email().map(normalize_email) else {
        return Ok(None);
    };

    if let Some(mut user) = find_by_email(&email).await? {
        if user.email_verified_at.is_none() {
            return claim_unverified(user, profile).await.map(Some);
        }

        if user.provider.is_none() {
            update!(user {
                provider: &profile.provider,
                provider_id: &profile.id
            })
            .await?;
        }

        return Ok(Some(user));
    }

    if !auth_gates::charter().allows_signup() {
        return Ok(None);
    }

    let roles = auth_gates::charter().resolve_default_roles().await?;

    let user = create!(User {
        name: profile.name.as_deref().unwrap_or(&email).to_string(),
        email: &email,
        email_verified_at: laravel::now(),
        provider: &profile.provider,
        provider_id: &profile.id,
    })
    .await?;

    for role in &roles {
        user.assign_role(role).await?;
    }

    Ok(Some(user))
}

/// Matches regardless of case, preferring the normalized spelling when legacy rows collide.
async fn find_by_email(email: &str) -> laravel::Result<Option<User>> {
    User::query()
        .filter(db::raw!("lower(email) = lower({email}::text)"))
        .order_by(db::raw!("(email = {email})").desc())
        .order_by(User::created_at)
        .first()
        .await
}

/// Hand an unverified account to the provider that proved ownership of its email.
async fn claim_unverified(mut user: User, profile: &social::User) -> laravel::Result<User> {
    let mut remember_token = user.remember_token.clone();

    if user.provider.is_some() {
        // Revoke before the claim commits, so a failure leaves the account claimable on retry...
        let token_ids = AccessToken::query()
            .filter(AccessToken::user_id.eq(user.id) & AccessToken::revoked_at.is_null())
            .pluck(AccessToken::id)
            .await?;

        for id in token_ids {
            tokens::revoke(id).await?;
        }

        remember_token = Some(new_session_generation());
    }

    update!(user {
        password: None,
        email_verified_at: laravel::now(),
        remember_token: remember_token,
        provider: &profile.provider,
        provider_id: &profile.id,
    })
    .await?;

    Ok(user)
}

/// A remember token that ends every existing session and remember cookie of its user.
fn new_session_generation() -> RememberToken {
    // The guard fingerprints a 20-character `generation:` prefix, which revokes sessions of
    // passwordless users on every session driver, including cookies...
    RememberToken::from(format!("{}:{}", laravel::str::random(20), laravel::str::random(39)))
}

pub async fn update(id: Uuid, changes: UserChanges) -> laravel::Result<User> {
    let mut user = User::query().filter(User::id.eq(id)).first_or_fail().await?;

    let name = checked_name(&user, changes.name)?;
    let email = checked_email(&user, changes.email).await?;

    if let Some(password) = &changes.password {
        validate_user_password(password).map_err(UserError::InvalidPassword)?;
    }

    let mut wanted = Vec::new();

    for role_id in changes.roles.iter().flatten() {
        wanted.push(Role::find_live_or_fail(*role_id).await?);
    }

    if name != user.name || email != user.email {
        update!(user {
            name: &name,
            email: &email,
            updated_at: laravel::now(),
        })
        .await?;
    }

    if let Some(password) = changes.password {
        update!(user {
            password: &password,
            updated_at: laravel::now(),
        })
        .await?;
    }

    if changes.roles.is_some() {
        sync_roles(&user, &wanted).await?;
    }

    Ok(user)
}

/// Change a user's own name or email. A new email address starts unverified.
pub async fn update_profile(user: &mut User, name: Option<String>, email: Option<String>) -> laravel::Result<()> {
    let name = checked_name(user, name)?;
    let email = checked_email(user, email).await?;

    if name == user.name && email == user.email {
        return Ok(());
    }

    let email_verified_at = if normalize_email(&user.email) == normalize_email(&email) {
        user.email_verified_at
    } else {
        None
    };

    update!(*user {
        name: &name,
        email: &email,
        email_verified_at: email_verified_at,
        updated_at: laravel::now(),
    })
    .await
}

pub async fn change_password(user: &mut User, current: &str, new_password: &str) -> laravel::Result<()> {
    ensure_password_auth()?;

    let Some(hash) = user.password.as_ref() else {
        return Err(UserError::NoPassword.into());
    };

    if !hash::check(current, hash).await {
        return Err(UserError::IncorrectPassword.into());
    }

    validate_user_password(new_password).map_err(UserError::InvalidPassword)?;

    update!(*user {
        password: new_password,
        updated_at: laravel::now(),
    })
    .await?;

    Ok(())
}

fn checked_name(user: &User, name: Option<String>) -> laravel::Result<String> {
    let Some(name) = name else {
        return Ok(user.name.clone());
    };

    validate_user_name(&name).map_err(UserError::InvalidName)?;
    Ok(name.trim().to_string())
}

async fn checked_email(user: &User, email: Option<String>) -> laravel::Result<String> {
    let Some(email) = email else {
        return Ok(user.email.clone());
    };

    let email = normalize_email(&email);
    validate_user_email(&email).map_err(UserError::InvalidEmail)?;

    if email != user.email {
        User::ensure_email_available(&email, Some(user.id)).await?;
    }

    Ok(email)
}

async fn sync_roles(user: &User, wanted: &[Role]) -> laravel::Result<()> {
    let current = user.live_roles().await?;

    for role in &current {
        if !wanted.iter().any(|wanted| wanted.id == role.id) {
            user.remove_role(role).await?;
        }
    }

    for role in wanted {
        if !current.iter().any(|current| current.id == role.id) {
            user.assign_role(role).await?;
        }
    }

    Ok(())
}
