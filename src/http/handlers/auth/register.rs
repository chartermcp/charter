use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::actions::users::{self, UserError};
use crate::http::handlers::auth::home;
use crate::models::User;
use crate::support::auth_gates;
use crate::support::ledger::{self, Source};

#[laravel::input]
#[validate(anyone)]
pub struct Register {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
}

pub async fn show() -> laravel::Result<Page> {
    ensure_open()?;

    Ok(inertia::render(
        "auth/Register",
        props! {
            authMode => auth_gates::charter().auth_mode()?.as_str(),
            allowSignup => true,
        },
    ))
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Redirect> {
    ensure_open()?;
    let form: Register = request.validate().await?;

    ledger::source(Source::Api);
    let user = users::register(&form.name, &form.email, form.password.as_str())
        .await
        .map_err(super::form_error)?;
    auth.login(&user).await?;

    Ok(redirect!(home::show))
}

fn ensure_open() -> laravel::Result<()> {
    match users::ensure_signup_allowed() {
        Ok(()) => Ok(()),
        Err(UserError::PasswordAuthDisabled | UserError::SignupDisabled) => Err(laravel::abort(404)),
        Err(error @ UserError::InvalidAuthMode(_)) => Err(error.into()),
        Err(
            error @ (UserError::InvalidName(_)
            | UserError::InvalidEmail(_)
            | UserError::InvalidPassword(_)
            | UserError::EmailTaken { .. }
            | UserError::DefaultRoleUnavailable(_)
            | UserError::NoPassword
            | UserError::IncorrectPassword),
        ) => Err(error.into()),
    }
}
