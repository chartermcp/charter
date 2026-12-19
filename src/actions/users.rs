//! Creating and changing users and the roles they hold.

use laravel::auth::social;
use laravel::hash;
use laravel::model::{create, update};
use laravel::str::Uuid;

use crate::models::{Role, User, normalize_email, validate_user_email, validate_user_name, validate_user_password};
use crate::support::auth_gates;

/// Fields left as `None` are not changed.
#[derive(Clone, Debug, Default)]
pub struct UserChanges {
    pub name: Option<String>,
    pub email: Option<String>,
    pub password: Option<String>,
    pub roles: Option<Vec<Uuid>>,
}

pub async fn create(name: &str, email: &str, password: &str, roles: &[Role]) -> laravel::Result<User> {
    validate_user_name(name).map_err(laravel::Error::msg)?;
    let email = normalize_email(email);
    validate_user_email(&email).map_err(laravel::Error::msg)?;
    validate_user_password(password).map_err(laravel::Error::msg)?;
    User::ensure_email_available(&email, None).await?;

    let user = create!(User {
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

    let Some(email) = profile.verified_email() else {
        return Ok(None);
    };

    if let Some(mut user) = User::query().filter(User::email.eq(email)).first().await? {
        if user.email_verified_at.is_none() {
            update!(user {
                password: None,
                email_verified_at: laravel::now()
            })
            .await?;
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
        name: profile.name.as_deref().unwrap_or(email).to_string(),
        email: email,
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

pub async fn update(id: Uuid, changes: UserChanges) -> laravel::Result<User> {
    let mut user = User::query().filter(User::id.eq(id)).first_or_fail().await?;

    let name = match changes.name {
        Some(name) => {
            validate_user_name(&name).map_err(laravel::Error::msg)?;
            name.trim().to_string()
        }
        None => user.name.clone(),
    };

    let email = match changes.email {
        Some(email) => {
            let email = normalize_email(&email);
            validate_user_email(&email).map_err(laravel::Error::msg)?;

            if email != user.email {
                User::ensure_email_available(&email, Some(user.id)).await?;
            }

            email
        }
        None => user.email.clone(),
    };

    if let Some(password) = &changes.password {
        validate_user_password(password).map_err(laravel::Error::msg)?;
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

pub async fn update_profile(user: &mut User, name: Option<String>, email: Option<String>) -> laravel::Result<()> {
    let changes = UserChanges {
        name,
        email,
        ..UserChanges::default()
    };

    *user = update(user.id, changes).await?;
    Ok(())
}

pub async fn change_password(user: &mut User, current: &str, new_password: &str) -> laravel::Result<()> {
    let Some(hash) = user.password.as_ref() else {
        return Err(laravel::Error::msg("account has no password"));
    };

    if !hash::check(current, hash).await {
        return Err(laravel::Error::msg("current password is incorrect"));
    }

    validate_user_password(new_password).map_err(laravel::Error::msg)?;

    update!(*user {
        password: new_password,
        updated_at: laravel::now(),
    })
    .await?;

    Ok(())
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
