use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::actions::users;
use crate::http::handlers::auth::home;
use crate::models::{User, validate_user_password};
use crate::support::auth_gates;

#[laravel::input]
#[validate(anyone)]
pub struct Register {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, unique(User::email))]
    email: String,
    #[validate(required)]
    password: Password,
}

pub async fn show() -> laravel::Result<Page> {
    let charter = auth_gates::charter();
    if !(charter.allows_signup() && charter.allows_password_auth()?) {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "auth/Register",
        props! {
            authMode => charter.auth_mode()?.as_str(),
            allowSignup => true,
        },
    ))
}

pub async fn store(auth: Auth<User>, form: ValidRequest<Register>) -> laravel::Result<Redirect> {
    let charter = auth_gates::charter();
    if !(charter.allows_signup() && charter.allows_password_auth()?) {
        return Err(laravel::abort(404));
    }

    validate_user_password(form.password.as_str()).map_err(laravel::Error::msg)?;

    let roles = charter.resolve_default_roles().await?;
    let user = users::create(&form.name, &form.email, form.password.as_str(), &roles).await?;
    auth.login(&user).await?;

    Ok(redirect!(home::show))
}
