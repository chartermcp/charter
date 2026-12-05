//! Map HTTP [`Principal`] credentials to the data-plane [`Actor`].

use database::v1::Actor;

use super::principal::Principal;

/// Build the `/v1` [`Actor`] from a resolved [`Principal`].
#[must_use]
pub(crate) fn actor_from_principal(principal: &Principal) -> Actor {
    Actor {
        user_id: principal.user_id(),
        role: principal.role().map(str::to_owned),
        label: principal.label().to_owned(),
    }
}
