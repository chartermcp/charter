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

//! Checks the access tokens Charter's control plane runs on. It only validates
//! tokens — it never obtains them, so there is no client secret here.
//!
//! An identity provider says who someone is; Charter's own database says what
//! they may do. Local development goes through the same [`Validator::verify`] as
//! production, using [`KeySource::Static`] instead of a network fetch.
//!
//! See `README.md` for setup and configuration.
//!
//! ```no_run
//! # async fn example() -> Result<(), oidc::OidcError> {
//! let config = oidc::OidcConfig::new("https://idp.example.com/realms/charter", "charter");
//! let validator = oidc::Validator::discovering(config, reqwest::Client::new());
//! let claims = validator.verify("eyJhbGciOi...").await?;
//! println!("{} @ {}", claims.sub, claims.iss);
//! # Ok(())
//! # }
//! ```

mod claims;
pub mod dev_issuer;
mod error;
mod keys;
mod validator;

pub use claims::Claims;
pub use dev_issuer::{DEV_ISSUER, DevIssuer};
pub use error::{OidcError, Result};
pub use keys::KeySource;
pub use validator::{ALLOWED_ALGORITHMS, OidcConfig, Validator};

/// Strip a trailing slash, since issuers differ on whether they send one.
///
/// Done once here so every comparison elsewhere can stay exact. Matching on a
/// prefix instead would accept `https://idp.example.com.evil.test`.
#[must_use]
pub fn normalize_issuer(issuer: &str) -> String {
    issuer.trim_end_matches('/').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_a_trailing_slash() {
        assert_eq!(
            normalize_issuer("https://idp.test/realms/charter/"),
            "https://idp.test/realms/charter"
        );
        assert_eq!(
            normalize_issuer("https://idp.test/realms/charter"),
            "https://idp.test/realms/charter"
        );
    }

    /// A look-alike host must not survive normalization.
    #[test]
    fn normalization_does_not_conflate_a_lookalike_host() {
        assert_ne!(
            normalize_issuer("https://idp.test/realms/charter"),
            normalize_issuer("https://idp.test.evil.test/realms/charter")
        );
    }
}
