use laravel::auth::Auth;
use laravel::inertia::Inertia;
use laravel::prelude::*;

use crate::http::handlers::auth::login;
use crate::models::User;

pub async fn destroy(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;
    inertia.clear_history();

    Ok(redirect!(login::show))
}
