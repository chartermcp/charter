//! Creating and changing users and the roles they hold.

use laravel::model::{create, update};
use laravel::str::Uuid;

use crate::models::{Role, User, normalize_email, validate_user_email, validate_user_name, validate_user_password};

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
