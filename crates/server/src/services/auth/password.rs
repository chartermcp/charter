//! Argon2id password hashing. Uses OWASP-recommended params (m=19456 KiB,
//! t=2, p=1). Hash output is the standard PHC string, stored verbatim in
//! `account.password`.
//!
//! Ported from `crates/api/src/services/auth/password.rs`, with the error type
//! localized to `argon2`'s own so the server's small `ApiError` enum doesn't
//! need to grow a `Password` variant. Not yet wired to a handler (the sign-in
//! surface lands in a later story), hence the blanket `dead_code` allow.
#![allow(dead_code)]

use argon2::password_hash::SaltString;
use argon2::password_hash::rand_core::OsRng;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};

type Result<T> = std::result::Result<T, argon2::password_hash::Error>;

const MEMORY_KIB: u32 = 19_456;
const TIME_COST: u32 = 2;
const PARALLELISM: u32 = 1;

fn hasher() -> Argon2<'static> {
    // Parameters are compile-time constants well within argon2's accepted
    // ranges (m >= 8, t >= 1, p >= 1); construction cannot fail.
    #[allow(clippy::expect_used)]
    let params = Params::new(MEMORY_KIB, TIME_COST, PARALLELISM, None)
        .expect("argon2 params are constant and valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a plaintext password. Returns the standard `$argon2id$...` PHC string.
pub(crate) fn hash(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = hasher().hash_password(password.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

/// Constant-time verify against a PHC string previously produced by `hash`.
pub(crate) fn verify(password: &str, phc: &str) -> Result<bool> {
    let parsed = PasswordHash::new(phc)?;
    Ok(hasher()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let h = hash("correct horse battery staple").unwrap();
        assert!(verify("correct horse battery staple", &h).unwrap());
        assert!(!verify("wrong", &h).unwrap());
    }

    #[test]
    fn different_salts_per_hash() {
        let a = hash("same").unwrap();
        let b = hash("same").unwrap();
        assert_ne!(
            a, b,
            "two hashes of the same password should differ (random salts)"
        );
    }
}
