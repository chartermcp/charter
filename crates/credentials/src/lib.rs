//! Operator-tunable password policy for the auth crate's credential flows.
//!
//! A [`PasswordPolicy`] is loaded once at startup from environment variables
//! ([`PasswordPolicy::from_env`]) and carried in the auth config.
//! [`validate`](PasswordPolicy::validate) accumulates every rule failure
//! into one [`validation::ValidationErrors`] so the caller can return a
//! single complete `422` response.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

pub mod rules;

use validation::rules::min_length;
use validation::{ValidationErrors, Validator};

/// Default minimum password length when `PASSWORD_MIN_LENGTH` is unset.
pub const DEFAULT_MIN_LENGTH: usize = 12;

/// Password requirements plus the password-signup toggle, sourced from the
/// environment. Cheap to clone; held inside the auth config.
#[expect(clippy::struct_excessive_bools)] // independent operator-set policy flags
#[derive(Debug, Clone)]
pub struct PasswordPolicy {
    /// Minimum number of characters. Counted by Unicode scalar values, not
    /// bytes.
    pub min_length: usize,
    /// Require at least one uppercase letter.
    pub require_uppercase: bool,
    /// Require at least one lowercase letter.
    pub require_lowercase: bool,
    /// Require at least one digit.
    pub require_number: bool,
    /// Require at least one special (non-alphanumeric, non-whitespace)
    /// character.
    pub require_special: bool,
    /// Whether `POST /api/auth/sign-up/email` accepts new registrations.
    /// Distinct from the auth crate's `email_password_enabled`, which gates
    /// both sign-up *and* sign-in.
    pub signup_enabled: bool,
}

impl Default for PasswordPolicy {
    fn default() -> Self {
        Self {
            min_length: DEFAULT_MIN_LENGTH,
            require_uppercase: false,
            require_lowercase: false,
            require_number: false,
            require_special: false,
            signup_enabled: true,
        }
    }
}

impl PasswordPolicy {
    /// Load the policy from environment variables: `PASSWORD_MIN_LENGTH`
    /// (default `12`), `PASSWORD_REQUIRE_UPPERCASE`/`_LOWERCASE`/`_NUMBER`/
    /// `_SPECIAL` (`"true"` to require, default off), and
    /// `ENABLE_PASSWORD_SIGNUP` (`"false"` to reject new sign-ups).
    pub fn from_env() -> Self {
        let min_length = std::env::var("PASSWORD_MIN_LENGTH")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_MIN_LENGTH);

        let require_uppercase =
            std::env::var("PASSWORD_REQUIRE_UPPERCASE").is_ok_and(|v| v == "true");
        let require_lowercase =
            std::env::var("PASSWORD_REQUIRE_LOWERCASE").is_ok_and(|v| v == "true");
        let require_number = std::env::var("PASSWORD_REQUIRE_NUMBER").is_ok_and(|v| v == "true");
        let require_special = std::env::var("PASSWORD_REQUIRE_SPECIAL").is_ok_and(|v| v == "true");

        let signup_enabled = std::env::var("ENABLE_PASSWORD_SIGNUP").map_or(true, |v| v != "false");

        Self {
            min_length,
            require_uppercase,
            require_lowercase,
            require_number,
            require_special,
            signup_enabled,
        }
    }

    /// Check `password` against every enabled rule, accumulating all
    /// failures. `field` (`"password"`, `"newPassword"`, ...) is the request
    /// attribute the resulting errors' `source.pointer` should name.
    pub fn validate(&self, password: &str, field: &str) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check(field, &password, |p| min_length(p, self.min_length));
        if self.require_uppercase {
            v.check(field, &password, |p| rules::has_uppercase(p));
        }
        if self.require_lowercase {
            v.check(field, &password, |p| rules::has_lowercase(p));
        }
        if self.require_number {
            v.check(field, &password, |p| rules::has_number(p));
        }
        if self.require_special {
            v.check(field, &password, |p| rules::has_special(p));
        }
        v.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strict() -> PasswordPolicy {
        PasswordPolicy {
            min_length: 8,
            require_uppercase: true,
            require_lowercase: true,
            require_number: true,
            require_special: true,
            signup_enabled: true,
        }
    }

    #[test]
    fn default_only_enforces_min_length() {
        let p = PasswordPolicy::default();
        assert_eq!(p.min_length, DEFAULT_MIN_LENGTH);
        assert!(p.signup_enabled);
        assert!(p.validate("twelve-chars", "password").is_ok());
        let err = p.validate("short12", "password").unwrap_err();
        assert_eq!(err.errors.len(), 1);
        assert_eq!(err.errors[0].code, "min_length");
    }

    #[test]
    fn default_rejects_eleven_chars_and_accepts_twelve() {
        let p = PasswordPolicy::default();
        assert!(p.validate("eleven-chr!", "password").is_err());
        assert!(p.validate("twelve-chrs!", "password").is_ok());
    }

    #[test]
    fn accumulates_every_failure() {
        let err = strict().validate("abc", "password").unwrap_err();
        let codes: Vec<&str> = err.errors.iter().map(|e| e.code).collect();
        assert_eq!(
            codes,
            vec![
                "min_length",
                "password_uppercase",
                "password_number",
                "password_special",
            ]
        );
    }

    #[test]
    fn short_and_no_uppercase_reports_both() {
        let policy = PasswordPolicy {
            require_uppercase: true,
            ..PasswordPolicy::default()
        };
        let err = policy.validate("abc", "password").unwrap_err();
        let codes: Vec<&str> = err.errors.iter().map(|e| e.code).collect();
        assert_eq!(codes, vec!["min_length", "password_uppercase"]);
    }

    #[test]
    fn strict_policy_accepts_a_compliant_password() {
        assert!(strict().validate("Sup3r$ecret", "password").is_ok());
    }

    #[test]
    fn field_is_carried_into_errors() {
        let err = PasswordPolicy::default()
            .validate("x", "newPassword")
            .unwrap_err();
        assert_eq!(err.errors[0].field, "newPassword");
    }

    /// An empty password is just the zero-length end of `min_length`, not a
    /// distinct rule.
    #[test]
    fn rejects_empty_password_as_too_short() {
        let err = PasswordPolicy::default()
            .validate("", "password")
            .unwrap_err();
        assert_eq!(err.errors.len(), 1);
        assert_eq!(err.errors[0].code, "min_length");
        assert_eq!(err.errors[0].field, "password");
    }
}
