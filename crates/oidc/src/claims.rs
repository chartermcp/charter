//! The claims Charter reads from a validated token.
//!
//! Roles are not among them: Charter decides those itself, so nobody can grant
//! themselves access by editing a group at the identity provider.

use serde::{Deserialize, Deserializer};

/// A validated token's claims. Having one means every check already passed.
#[derive(Debug, Clone, Deserialize)]
pub struct Claims {
    /// Issuer, already checked against the configured one.
    pub iss: String,
    /// The provider's permanent id for this person. Admin identities are keyed
    /// on this rather than email, which can change hands.
    pub sub: String,
    /// Expiry, seconds since the Unix epoch.
    pub exp: i64,
    /// When the token was issued, if the issuer says. Bounds its lifetime.
    #[serde(default)]
    pub iat: Option<i64>,
    /// Not valid before this time, if the issuer says. `Validator::verify`
    /// checks it; without a field here `jsonwebtoken` has nothing to read.
    #[serde(default)]
    pub nbf: Option<i64>,
    /// Email, when the provider is set up to include it. See `README.md`.
    #[serde(default)]
    pub email: Option<String>,
    /// Whether the provider vouches for that address. Only a `true` may claim an
    /// admin row, or registering the address elsewhere would be enough to take
    /// one over.
    #[serde(default, deserialize_with = "lenient_bool")]
    pub email_verified: Option<bool>,
    /// Display name, when present.
    #[serde(default)]
    pub name: Option<String>,
}

impl Claims {
    /// The address usable for claiming an admin row, or `None`.
    ///
    /// Missing, unverified, and unreadable all give `None`, so a caller can't
    /// mistake an absent flag for a verified address.
    #[must_use]
    pub fn verified_email(&self) -> Option<&str> {
        match (self.email.as_deref(), self.email_verified) {
            (Some(email), Some(true)) => Some(email),
            _ => None,
        }
    }
}

/// Read `email_verified` as a boolean or as the strings `"true"` / `"false"`,
/// which some providers send. Anything else reads as unverified.
fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match raw {
        Some(serde_json::Value::Bool(b)) => Some(b),
        Some(serde_json::Value::String(s)) => match s.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(json: serde_json::Value) -> Claims {
        serde_json::from_value(json).expect("claims deserialize")
    }

    #[test]
    fn reads_a_boolean_email_verified() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
            "email": "a@b.test", "email_verified": true,
        }));
        assert_eq!(c.verified_email(), Some("a@b.test"));
    }

    #[test]
    fn accepts_the_string_form_some_issuers_emit() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
            "email": "a@b.test", "email_verified": "true",
        }));
        assert_eq!(c.verified_email(), Some("a@b.test"));
    }

    #[test]
    fn an_unverified_address_is_not_usable() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
            "email": "a@b.test", "email_verified": false,
        }));
        assert_eq!(c.verified_email(), None);
    }

    /// The case a permissive default would get wrong.
    #[test]
    fn a_missing_flag_is_not_treated_as_verified() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
            "email": "a@b.test",
        }));
        assert_eq!(c.email_verified, None);
        assert_eq!(c.verified_email(), None);
    }

    #[test]
    fn a_nonsense_flag_value_is_not_treated_as_verified() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
            "email": "a@b.test", "email_verified": "yes",
        }));
        assert_eq!(c.verified_email(), None);
    }

    #[test]
    fn an_address_without_a_flag_at_all_is_not_usable() {
        let c = claims(serde_json::json!({
            "iss": "https://idp.test", "sub": "abc", "exp": 1,
        }));
        assert_eq!(c.verified_email(), None);
    }
}
