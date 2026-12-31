use laravel::http::{Method, Next, middleware};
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

    if matches!(*request.method(), Method::GET | Method::HEAD) {
        User::remember_live_roles();
    }

    let admin_role = &auth_gates::charter().admin_role;
    let roles = user.live_roles_once().await?;
    if !roles.iter().any(|role| &role.name == admin_role) {
        return Err(laravel::abort_with(
            403,
            "Console access requires an administrator role.",
        ));
    }

    ledger::source(Source::Console);
    ledger::acting_as_with_roles(&user, &roles);

    Ok(next.run(request).await)
}
