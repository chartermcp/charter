//! Opaque token generation and hashing.
//!
//! - Session cookies are 32 random bytes emitted as URL-safe base64 (no
//!   padding). Stored verbatim in `session.token`.
//! - API keys carry a configurable prefix (default `sna_`) plus 32 random
//!   bytes. Stored in the DB as SHA-256(base64url-no-pad) of the full
//!   plaintext — matches Better Auth's `defaultKeyHasher`.
//!
//! Ported verbatim from `crates/api/src/services/auth/tokens.rs`. Only
//! [`hash_api_key`] is on the server's hot path today (the bearer middleware);
//! the minting/hint helpers are retained for parity with the `api` surface, so
//! the module carries a blanket `dead_code` allow.
#![allow(dead_code)]

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};

/// Default prefix matching Better Auth's existing Charter keys (`sna_…`).
pub(crate) const DEFAULT_API_KEY_PREFIX: &str = "sna_";

/// 32 random bytes (256 bits of entropy), URL-safe base64, no padding.
/// Length is 43 characters.
pub(crate) fn random_session_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Mint a fresh plaintext API key. Returns the full token (`{prefix}{random}`)
/// — the caller hashes it with [`hash_api_key`] before persisting.
pub(crate) fn random_api_key(prefix: &str) -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let suffix = URL_SAFE_NO_PAD.encode(bytes);
    format!("{prefix}{suffix}")
}

/// Hash an API key the same way Better Auth does: SHA-256 → base64url, no padding.
///
/// Constant-time-safe to compare hashes because we look them up via an indexed
/// equality lookup; no manual `==` on secrets is performed.
pub(crate) fn hash_api_key(plaintext: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plaintext.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// First `n` characters of the plaintext key.
///
/// Stored as a hint so the API can safely show users which key they're looking
/// at (e.g. `sna_abc…`). Defaults to 6 chars — same as Better Auth's
/// `startingCharactersConfig`.
pub(crate) fn key_prefix_hint(plaintext: &str, n: usize) -> String {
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
        assert!(k.starts_with("sna_"));
        // prefix (4) + 32-byte base64url (43) = 47 chars
        assert_eq!(k.len(), 47);
    }

    #[test]
    fn hash_is_deterministic_and_43_chars() {
        let h1 = hash_api_key("sna_example");
        let h2 = hash_api_key("sna_example");
        assert_eq!(h1, h2, "same input → same hash");
        assert_eq!(h1.len(), 43, "SHA-256 base64url no-pad is 43 chars");
    }

    #[test]
    fn hash_differs_for_different_input() {
        assert_ne!(hash_api_key("a"), hash_api_key("b"));
    }

    #[test]
    fn prefix_hint_takes_first_n_chars() {
        assert_eq!(key_prefix_hint("sna_abcdef0123", 6), "sna_ab");
    }
}
