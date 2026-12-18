use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::http::handlers::auth::page;
use crate::models::User;
use crate::support::auth_gates;

#[laravel::auth::page(home)]
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let charter = auth_gates::charter();
    if !charter.disable_console && user.has_role(&charter.admin_role).await? {
        return Ok(Redirect::to("/console/profile").into_response());
    }

    Ok(page::render(&user, None).await?.into_response())
}
