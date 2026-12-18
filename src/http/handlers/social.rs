use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::prelude::*;

use crate::actions::users;
use crate::http::handlers::auth::{home, login};
use crate::models::User;
use crate::support::auth_gates;

pub async fn redirect(Params(provider): Params<Provider>) -> laravel::Result<Redirect> {
    if !auth_gates::charter().allows_sso()? {
        return Err(laravel::abort(404));
    }

    social::redirect(provider)
}

pub async fn callback(Params(provider): Params<Provider>, auth: Auth<User>) -> laravel::Result<Redirect> {
    if !auth_gates::charter().allows_sso()? {
        return Err(laravel::abort(404));
    }

    let profile = match social::user(provider).await {
        Ok(profile) => profile,
        Err(social::Error::Denied) => {
            return Ok(redirect!(login::show).with("status", "You cancelled the social login."));
        }
        Err(error) => return Err(error.into()),
    };

    let Some(user) = users::find_or_create_from_social(&profile).await? else {
        return Ok(redirect!(login::show).with(
            "status",
            "We couldn't sign you in. Your email may be unverified, or signups may be disabled.",
        ));
    };

    auth.login(&user).remember(true).await?;

    let charter = auth_gates::charter();
    if !charter.disable_console && user.has_role(&charter.admin_role).await? {
        return Ok(Redirect::intended(crate::http::handlers::console::index, ()));
    }

    Ok(Redirect::intended(home::show, ()))
}
