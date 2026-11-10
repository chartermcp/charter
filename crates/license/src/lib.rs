//! License keys for paid Charter features.
//!
//! A key is a PASETO v4.public token (Platform-Agnostic Security Tokens,
//! version 4, public mode). The signer holds the private key. This crate
//! checks the signature and reads the claims.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::str_to_string,
    )
)]

mod keys;
mod refresh;
mod token;

pub use keys::{TrustedKey, embedded_keys, generate_signer, parse_trusted_keys, trusted_keys};
pub use refresh::{Refresh, Remote, decide};
pub use token::{Feature, IssueInput, LicenseError, Signer, Verified, issue, verify};

/// Paid features the running process may mount.
///
/// Four independent switches. Organizations still forces invitations and
/// SSO off inside [`PaidFeatures::resolve`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaidFeatures {
    pub console: bool,
    pub organizations: bool,
    pub invitations: bool,
    pub sso: bool,
}

impl PaidFeatures {
    /// No paid routes. This is the free tier.
    #[must_use]
    pub const fn free() -> Self {
        Self {
            console: false,
            organizations: false,
            invitations: false,
            sso: false,
        }
    }

    /// Turn features on only when `license` allows them and the operator has
    /// not switched them off.
    #[allow(clippy::fn_params_excessive_bools)]
    #[must_use]
    pub fn resolve(
        license: Option<&Verified>,
        no_console: bool,
        no_organizations: bool,
        no_invitations: bool,
        no_sso: bool,
    ) -> Self {
        let allows = |feature: Feature| license.is_some_and(|lic| lic.allows(feature));
        let organizations = allows(Feature::Organizations) && !no_organizations;
        Self {
            console: allows(Feature::Console) && !no_console,
            organizations,
            invitations: organizations && allows(Feature::Invitations) && !no_invitations,
            sso: organizations && allows(Feature::Sso) && !no_sso,
        }
    }
}

/// Where `charter license set` stores a key, unless `CHARTER_LICENSE_PATH` is set.
#[must_use]
pub fn default_license_path() -> std::path::PathBuf {
    let dir = std::env::var_os("CHARTER_LICENSE_PATH").map(std::path::PathBuf::from);
    if let Some(path) = dir {
        return path;
    }
    let base = std::env::var_os("XDG_CONFIG_HOME").map_or_else(
        || {
            std::env::var_os("HOME").map_or_else(
                || std::path::PathBuf::from("."),
                |home| std::path::PathBuf::from(home).join(".config"),
            )
        },
        std::path::PathBuf::from,
    );
    base.join("charter").join("license")
}

/// Read a stored key. Missing file is `Ok(None)`.
///
/// # Errors
///
/// Returns an error when the path exists but cannot be read.
pub fn read_stored(path: &std::path::Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let token = raw.trim().to_owned();
            if token.is_empty() {
                Ok(None)
            } else {
                Ok(Some(token))
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Write a key so only the current user can read it.
///
/// # Errors
///
/// Returns an error when the directory or file cannot be created.
pub fn write_stored(path: &std::path::Path, token: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(token.as_bytes())?;
        file.write_all(b"\n")?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, format!("{token}\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono::Utc;

    fn at(y: i32, m: u32, d: u32) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    #[test]
    fn no_license_mounts_nothing() {
        let flags = PaidFeatures::resolve(None, false, false, false, false);
        assert_eq!(flags, PaidFeatures::free());
    }

    #[test]
    fn a_pro_license_mounts_paid_routes_until_switched_off() {
        let signer = generate_signer("test").unwrap();
        let token = issue(
            &signer,
            &IssueInput {
                license_id: "lic-1",
                user_id: "user-1",
                email: "ada@example.com",
                org_id: None,
                plan: "pro",
                features: None,
                not_before: at(2026, 1, 1),
                exp: at(2027, 1, 1),
                grace_until: at(2027, 1, 15),
            },
        )
        .unwrap();
        let verified = verify(&token, &[signer.trusted_key()], at(2026, 6, 1)).unwrap();
        let on = PaidFeatures::resolve(Some(&verified), false, false, false, false);
        assert!(on.console && on.organizations && on.invitations && on.sso);

        let console_off = PaidFeatures::resolve(Some(&verified), true, false, false, false);
        assert!(!console_off.console);
        assert!(console_off.organizations);

        let orgs_off = PaidFeatures::resolve(Some(&verified), false, true, false, false);
        assert!(!orgs_off.organizations);
        assert!(!orgs_off.invitations);
        assert!(!orgs_off.sso);
        assert!(orgs_off.console);
    }
}
