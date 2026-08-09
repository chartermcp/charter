//! Why a token was rejected. Split out for the server log only — the HTTP layer
//! turns every one of these into a plain `401`, so a caller learns nothing about
//! which check failed.

use jsonwebtoken::Algorithm;

#[derive(Debug, thiserror::Error)]
/// Why a token was rejected.
pub enum OidcError {
    /// Not a readable token, so there was never a header to look at.
    #[error("token header could not be parsed: {0}")]
    MalformedToken(String),

    /// The token asked for an algorithm we don't accept. See
    /// [`ALLOWED_ALGORITHMS`](crate::ALLOWED_ALGORITHMS).
    #[error("token algorithm {0:?} is not permitted")]
    UnsupportedAlgorithm(Algorithm),

    /// No key id, so there is no way to tell which key should verify this.
    #[error("token has no `kid` header")]
    MissingKeyId,

    /// The key id matched nothing, even after refreshing.
    #[error("no signing key matches kid `{0}`")]
    UnknownKeyId(String),

    /// Keys could not be fetched and nothing usable was cached.
    #[error("signing keys unavailable: {0}")]
    KeysUnavailable(String),

    /// The signature, issuer, audience, or expiry check failed.
    #[error("token rejected: {0}")]
    Invalid(String),

    /// Valid for longer than this deployment allows, so a misconfigured client
    /// can't hand out a year-long credential.
    #[error("token lifetime of {actual}s exceeds the {max}s maximum")]
    LifetimeTooLong { actual: i64, max: u64 },

    /// The discovery document named a different issuer than the configured one,
    /// so its keys aren't trusted.
    #[error("discovery document issuer `{found}` does not match configured `{expected}`")]
    IssuerMismatch { found: String, expected: String },
}

/// Shorthand for a result carrying an [`OidcError`].
pub type Result<T> = std::result::Result<T, OidcError>;
