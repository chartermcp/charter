use laravel::auth::Authenticated;

use crate::http::handlers::auth::page;
use crate::models::User;

#[laravel::auth::page(home)]
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<impl laravel::http::IntoResponse> {
    page::render(&user, None).await
}
