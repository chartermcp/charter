use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::ValidRequest;

use crate::http::handlers::auth::home;
use crate::models::User;
use crate::support::auth_gates;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

#[laravel::query]
pub struct LoginPageQuery {
    #[serde(default)]
    pub intended: Option<String>,
}

#[laravel::auth::page(login)]
pub async fn show(session: Session, Query(query): Query<LoginPageQuery>) -> laravel::Result<Page> {
    if let Some(intended) = query.intended.as_deref() {
        super::remember_docs_intent(&session, intended);
    }

    let charter = auth_gates::charter();

    Ok(inertia::render(
        "auth/Login",
        props! {
            authMode => charter.auth_mode()?.as_str(),
            allowSignup => charter.allows_signup() && charter.allows_password_auth()?,
            ssoProviders => if charter.allows_sso()? {
                auth_gates::configured_sso_providers()
            } else {
                Vec::<&str>::new()
            },
        },
    ))
}

pub async fn store(auth: Auth<User>, login: ValidRequest<Login>) -> laravel::Result<Redirect> {
    if !auth_gates::charter().allows_password_auth()? {
        return Err(laravel::Error::msg("password authentication is disabled"));
    }

    let limit = Limit::per_minute(5);
    let key = format!("login:{}|{}", login.email.to_lowercase(), login.request().ip_network());

    rate_limit::check(&key, limit).await??;

    if let Err(error) = auth
        .attempt(&login.email, &login.password)
        .remember(login.remember)
        .await
    {
        rate_limit::hit(&key, limit).await?;
        return Err(error);
    }

    rate_limit::clear(&key).await?;

    let charter = auth_gates::charter();
    if !charter.disable_console
        && let Some(user) = auth.user().await?
        && user.has_role(&charter.admin_role).await?
    {
        return Ok(Redirect::intended(crate::http::handlers::console::index, ()));
    }

    super::forget_inaccessible_console_intent(login.request().session()?);

    Ok(Redirect::intended(home::show, ()))
}
