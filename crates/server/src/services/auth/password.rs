//! Argon2id password hashing. Uses OWASP-recommended params (m=19456 KiB,
//! t=2, p=1). Hash output is the standard PHC string, stored verbatim in
//! `account.password`.
//!
//! `hash` and `verify` are `pub` so the CLI produces hashes the server accepts;
//! a second copy could drift and lock operators out.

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
    #[expect(clippy::expect_used)]
    let params = Params::new(MEMORY_KIB, TIME_COST, PARALLELISM, None)
        .expect("argon2 params are constant and valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a plaintext password. Returns the standard `$argon2id$...` PHC string.
pub fn hash(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = hasher().hash_password(password.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

/// Constant-time verify against a PHC string previously produced by `hash`.
pub fn verify(password: &str, phc: &str) -> Result<bool> {
    let parsed = PasswordHash::new(phc)?;
    Ok(hasher()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// Run a throwaway verification so a request for a nonexistent account costs
/// the same as one for a real account, removing the timing signal that would
/// otherwise reveal which emails exist.
pub fn verify_dummy(password: &str) {
    use std::sync::LazyLock;
    static DUMMY: LazyLock<Option<String>> =
        LazyLock::new(|| hash("charter-timing-equalizer").ok());
    if let Some(phc) = DUMMY.as_ref() {
        let _ = verify(password, phc);
    }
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

    #[test]
    fn verify_dummy_never_panics() {
        verify_dummy("");
        verify_dummy("anything at all");
    }

    #[test]
    fn verify_still_round_trips_after_dummy_use() {
        verify_dummy("noise");
        let h = hash("correct horse battery staple").unwrap();
        assert!(verify("correct horse battery staple", &h).unwrap());
    }
}
