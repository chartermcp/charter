//! Ledger subjects for a request that already knows who is acting.

#[cfg(feature = "pro")]
use kernel::ledger::Entity;
use kernel::ledger::{Activity, AuditSubject};

#[cfg(feature = "pro")]
use crate::handlers::auth::principal::Principal;
use crate::state::AppState;

/// Appends as the operator `require_admin` stashed, tagged with `source`.
pub(crate) fn for_actor(state: &AppState, actor: &AuditSubject, source: &'static str) -> Activity {
    Activity::new(state.ledger(), actor.0.clone(), source)
}

/// Registry and auth HTTP mutations.
pub(crate) fn http(state: &AppState, actor: &AuditSubject) -> Activity {
    for_actor(state, actor, "http")
}

/// Console and other surfaces that hold a [`Principal`] rather than an [`AuditSubject`].
#[cfg(feature = "pro")]
pub(crate) fn for_principal(
    state: &AppState,
    principal: &Principal,
    source: &'static str,
) -> Activity {
    let user = principal.user();
    let kind = if user.is_admin() { "admin" } else { "user" };
    Activity::new(
        state.ledger(),
        Entity {
            kind: kind.to_owned(),
            id: user.id.to_string(),
            label: Some(user.name.clone()),
        },
        source,
    )
}
