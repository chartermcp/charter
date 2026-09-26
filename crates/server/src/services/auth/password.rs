//! Argon2id password hashing. Uses OWASP-recommended params (m=19456 KiB,
//! t=2, p=1) outside tests. Hash output is the standard PHC string, stored
//! verbatim in `account.password`.
//!
//! `hash` and `verify` are `pub` so the CLI produces hashes the server accepts;
//! a second copy could drift and lock operators out.
//!
//! Integration tests call [`enable_fast_hashing_for_tests`] so signup/verify
//! loops do not pay OWASP cost; lib unit tests get the cheap params via
//! `cfg(test)`. Production binaries never flip that flag.

use std::sync::atomic::{AtomicBool, Ordering};

use argon2::password_hash::SaltString;
use argon2::password_hash::rand_core::OsRng;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};

type Result<T> = std::result::Result<T, argon2::password_hash::Error>;

/// OWASP-recommended memory cost (KiB). Kept as a named constant so a unit
/// test can pin the production value.
pub const MEMORY_KIB: u32 = 19_456;
/// OWASP-recommended time cost.
pub const TIME_COST: u32 = 2;
const PARALLELISM: u32 = 1;

/// Cheap params for the test harness only — still Argon2id, just not OWASP-slow.
const TEST_MEMORY_KIB: u32 = 1_024;
const TEST_TIME_COST: u32 = 1;

/// Set by [`enable_fast_hashing_for_tests`]. Process-wide; tests run one server
/// per process so a single flip is enough.
static FAST_HASHING_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// Use cheap Argon2 params for [`hash`] (and therefore [`verify_dummy`]) in
/// this process. Call from test harnesses only — never from `charter serve`.
pub fn enable_fast_hashing_for_tests() {
    FAST_HASHING_FOR_TESTS.store(true, Ordering::Relaxed);
}

fn use_fast_params() -> bool {
    cfg!(test) || FAST_HASHING_FOR_TESTS.load(Ordering::Relaxed)
}

fn hasher() -> Argon2<'static> {
    let (memory, time) = if use_fast_params() {
        (TEST_MEMORY_KIB, TEST_TIME_COST)
    } else {
        (MEMORY_KIB, TIME_COST)
    };
    // Parameters are compile-time constants well within argon2's accepted
    // ranges (m >= 8, t >= 1, p >= 1); construction cannot fail.
    #[expect(clippy::expect_used)]
    let params =
        Params::new(memory, time, PARALLELISM, None).expect("argon2 params are constant and valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a plaintext password. Returns the standard `$argon2id$...` PHC string.
pub fn hash(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = hasher().hash_password(password.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

/// Constant-time verify against a PHC string previously produced by `hash`.
///
/// Uses [`Argon2::default`] so the PHC-embedded params win — hashes produced
/// under either OWASP or test-cheap settings both verify.
pub fn verify(password: &str, phc: &str) -> Result<bool> {
    let parsed = PasswordHash::new(phc)?;
    Ok(Argon2::default()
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
    fn production_params_stay_owasp() {
        assert_eq!(MEMORY_KIB, 19_456);
        assert_eq!(TIME_COST, 2);
    }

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
