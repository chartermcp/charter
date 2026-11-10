//! Decide what to do with the stored license after a refresh attempt.

use chrono::DateTime;
use chrono::Utc;

use crate::keys::TrustedKey;
use crate::token::Verified;
use crate::token::verify;

/// What the license server returned.
pub enum Remote {
    /// The network failed, or the server did not answer with a token.
    Unreachable,
    /// The server says this license is gone.
    Gone,
    /// A replacement token string.
    Token(String),
}

/// What `charter license refresh` should do with the file it already has.
pub enum Refresh {
    /// Leave the stored token in place.
    Keep,
    /// Replace it with a token that checked out.
    Replace(Box<Verified>),
    /// Delete it. The next start is the free tier.
    Clear,
}

/// Choose keep, replace, or clear.
///
/// A network failure never deletes a stored token. A replacement that does
/// not check out is ignored while the current token is still inside its
/// grace window.
#[must_use]
pub fn decide(
    current: &Verified,
    remote: Remote,
    keys: &[TrustedKey],
    now: DateTime<Utc>,
) -> Refresh {
    match remote {
        Remote::Unreachable => Refresh::Keep,
        Remote::Gone => Refresh::Clear,
        Remote::Token(token) => match verify(&token, keys, now) {
            Ok(verified) => Refresh::Replace(Box::new(verified)),
            Err(_) if now <= current.grace_until => Refresh::Keep,
            Err(_) => Refresh::Clear,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate_signer;
    use crate::token::IssueInput;
    use crate::token::issue;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    fn current() -> (crate::token::Signer, Verified) {
        let signer = generate_signer("kid").unwrap();
        let token = issue(
            &signer,
            &IssueInput {
                license_id: "lic",
                user_id: "user",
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
        (signer, verified)
    }

    #[test]
    fn a_network_failure_keeps_the_stored_token() {
        let (signer, verified) = current();
        let decision = decide(
            &verified,
            Remote::Unreachable,
            &[signer.trusted_key()],
            at(2026, 6, 1),
        );
        assert!(matches!(decision, Refresh::Keep));
    }

    #[test]
    fn a_missing_license_clears_the_stored_token() {
        let (signer, verified) = current();
        let decision = decide(
            &verified,
            Remote::Gone,
            &[signer.trusted_key()],
            at(2026, 6, 1),
        );
        assert!(matches!(decision, Refresh::Clear));
    }

    #[test]
    fn a_bad_replacement_is_ignored_during_grace() {
        let (signer, verified) = current();
        let decision = decide(
            &verified,
            Remote::Token("v4.public.not-a-token".to_owned()),
            &[signer.trusted_key()],
            at(2027, 1, 10),
        );
        assert!(matches!(decision, Refresh::Keep));
    }
}
