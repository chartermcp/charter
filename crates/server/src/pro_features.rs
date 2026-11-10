//! Pro runtime feature toggles (organizations, invitations, SSO).
//!
//! The CLI turns these on from a checked license. Operators can still force
//! a feature off with `CHARTER_DISABLE_*` or `--no-*` on `serve`.

/// Whether a disable env/flag value is truthy (`1`/`true`/`on`/`yes`).
#[must_use]
pub fn disables(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

#[must_use]
pub fn organizations_disabled_from_env() -> bool {
    disables(
        std::env::var("CHARTER_DISABLE_ORGANIZATIONS")
            .ok()
            .as_deref(),
    )
}

#[must_use]
pub fn invitations_disabled_from_env() -> bool {
    disables(std::env::var("CHARTER_DISABLE_INVITATIONS").ok().as_deref())
}

#[must_use]
pub fn sso_disabled_from_env() -> bool {
    disables(std::env::var("CHARTER_DISABLE_SSO").ok().as_deref())
}

/// Effective Pro feature flags after applying disable dependency rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProFeatures {
    pub organizations: bool,
    pub invitations: bool,
    pub sso: bool,
}

impl ProFeatures {
    /// Build from the three on/off switches. Disabling organizations forces
    /// invitations and SSO off.
    #[must_use]
    pub const fn new(organizations: bool, invitations: bool, sso: bool) -> Self {
        Self {
            organizations,
            invitations: organizations && invitations,
            sso: organizations && sso,
        }
    }

    /// Read disable env vars (default all on).
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(
            !organizations_disabled_from_env(),
            !invitations_disabled_from_env(),
            !sso_disabled_from_env(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabling_orgs_forces_invites_and_sso_off() {
        let flags = ProFeatures::new(false, true, true);
        assert!(!flags.organizations);
        assert!(!flags.invitations);
        assert!(!flags.sso);
    }

    #[test]
    fn orgs_on_allows_invite_and_sso_toggles() {
        let flags = ProFeatures::new(true, false, true);
        assert!(flags.organizations);
        assert!(!flags.invitations);
        assert!(flags.sso);
    }
}
