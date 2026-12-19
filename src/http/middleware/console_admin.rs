use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::models::User;
use crate::support::auth_gates;
use crate::support::ledger::{self, Source};

/// Requires an authenticated user holding `CHARTER_ADMIN_ROLE` and attributes ledger writes to
/// that user with `source = "console"`.
#[middleware]
pub async fn require_console_admin(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(user) = request.user::<User>().await? else {
        return Err(laravel::abort_with(
            403,
            "Sign in with an administrator account to access the console.",
        ));
    };

    let admin_role = &auth_gates::charter().admin_role;
    if !user.has_role(admin_role).await? {
        return Err(laravel::abort_with(
            403,
            "Console access requires an administrator role.",
        ));
    }

    ledger::source(Source::Console);
    ledger::acting_as(&user).await?;

    Ok(next.run(request).await)
}
