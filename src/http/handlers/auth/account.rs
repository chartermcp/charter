use laravel::auth::Authenticated;
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::actions::users;
use crate::http::handlers::auth::home;
use crate::models::User;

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
    Authenticated(mut user): Authenticated<User>,
    form: ValidRequest<UpdateProfile>,
) -> laravel::Result<Redirect> {
    users::update_profile(&mut user, Some(form.name.clone()), Some(form.email.clone()))
        .await
        .map_err(super::form_error)?;

    Ok(redirect!(home::show).with("status", "Profile updated."))
}

pub async fn update_password(
    Authenticated(mut user): Authenticated<User>,
    form: ValidRequest<ChangePassword>,
) -> laravel::Result<Redirect> {
    users::change_password(&mut user, form.current_password.as_str(), form.password.as_str())
        .await
        .map_err(super::form_error)?;

    Ok(redirect!(home::show).with("status", "Password updated."))
}
