use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::ai::{Identity, conversations};
use crate::models::User;

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
) -> laravel::Result<Redirect> {
    if !conversations::delete(&Identity::from(&user), &id).await? {
        return Err(laravel::abort(404));
    }

    Ok(Redirect::to("/console/assistant"))
}
