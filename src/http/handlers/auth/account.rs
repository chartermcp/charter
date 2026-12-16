use laravel::auth::Authenticated;
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::actions::users::{self, UserChanges};
use crate::http::handlers::auth::home;
use crate::models::{User, validate_user_password};

#[laravel::input]
#[validate(anyone)]
pub struct UpdateProfile {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct ChangePassword {
    #[validate(required)]
    current_password: Password,
    #[validate(required)]
    password: Password,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    form: ValidRequest<UpdateProfile>,
) -> laravel::Result<Redirect> {
    users::update(
        user.id,
        UserChanges {
            name: Some(form.name.clone()),
            email: Some(form.email.clone()),
            ..UserChanges::default()
        },
    )
    .await?;

    Ok(redirect!(home::show).with("status", "Profile updated."))
}

pub async fn update_password(
    Authenticated(mut user): Authenticated<User>,
    form: ValidRequest<ChangePassword>,
) -> laravel::Result<Redirect> {
    validate_user_password(form.password.as_str()).map_err(laravel::Error::msg)?;
    users::change_password(
        &mut user,
        form.current_password.as_str(),
        form.password.as_str(),
    )
    .await?;

    Ok(redirect!(home::show).with("status", "Password updated."))
}
