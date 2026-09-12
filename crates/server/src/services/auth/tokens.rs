//! Opaque token generation and hashing.
//!
//! - Session cookies are 32 random bytes emitted as URL-safe base64 (no
//!   padding). Stored verbatim in `session.token`.
//! - API keys carry a configurable prefix (default `crt_`) plus 32 random
//!   bytes. Stored in `api_keys.token_hash` as SHA-256(base64url-no-pad) of
//!   the full plaintext.
//!
//! The API-key half is `pub` so the CLI mints keys through this same code —
//! a second copy of the hashing could drift and stop keys validating.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};

/// Default prefix every Charter API key carries (`crt_…`).
pub const DEFAULT_API_KEY_PREFIX: &str = "crt_";

/// 32 random bytes (256 bits of entropy), URL-safe base64, no padding.
/// Length is 43 characters.
pub(crate) fn random_session_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Mint a fresh plaintext API key. Returns the full token (`{prefix}{random}`)
/// — the caller hashes it with [`hash_api_key`] before persisting.
pub fn random_api_key(prefix: &str) -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let suffix = URL_SAFE_NO_PAD.encode(bytes);
    format!("{prefix}{suffix}")
}

/// Hash an API key: SHA-256 → base64url, no padding.
///
/// Plain SHA-256 rather than a password KDF is correct here — the input is 256
/// bits of generated entropy, not a human-chosen secret, so there is nothing to
/// brute-force. Compared via indexed equality lookup, never a manual `==`.
pub fn hash_api_key(plaintext: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plaintext.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// First `n` characters of the plaintext key, stored in `token_prefix` as a
/// display hint (e.g. `crt_ab…`). Callers pass 6.
pub fn key_prefix_hint(plaintext: &str, n: usize) -> String {
    plaintext.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn produces_43_char_string() {
        let t = random_session_token();
        assert_eq!(t.len(), 43);
    }

    #[test]
    fn returns_distinct_tokens() {
        let a = random_session_token();
        let b = random_session_token();
        assert_ne!(a, b);
    }

    #[test]
    fn api_key_starts_with_prefix() {
        let k = random_api_key(DEFAULT_API_KEY_PREFIX);
        assert!(k.starts_with("crt_"));
        // prefix (4) + 32-byte base64url (43) = 47 chars
        assert_eq!(k.len(), 47);
    }

    #[test]
    fn hash_is_deterministic_and_43_chars() {
        let h1 = hash_api_key("crt_example");
        let h2 = hash_api_key("crt_example");
        assert_eq!(h1, h2, "same input → same hash");
        assert_eq!(h1.len(), 43, "SHA-256 base64url no-pad is 43 chars");
    }

    #[test]
    fn hash_differs_for_different_input() {
        assert_ne!(hash_api_key("a"), hash_api_key("b"));
    }

    #[test]
    fn prefix_hint_takes_first_n_chars() {
        assert_eq!(key_prefix_hint("crt_abcdef0123", 6), "crt_ab");
    }
}
