use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::models::User;
use crate::support::ledger::{self, Source};

/// Attributes ledger writes on the self-service account routes to the signed-in user.
#[middleware]
pub async fn attribute_to_account(request: Request, next: Next) -> laravel::Result<Response> {
    if !matches!(request.method().as_str(), "GET" | "HEAD")
        && let Some(user) = request.user::<User>().await?
    {
        ledger::source(Source::Api);
        ledger::acting_as(&user).await?;
    }

    Ok(next.run(request).await)
}
