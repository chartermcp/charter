//! PKCE (RFC 7636) S256 challenge/verifier helpers. We always send PKCE on
//! the authorization request even when the provider treats it as optional —
//! it eliminates the most common code-interception attack class for free.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};

/// 64 random bytes → 86 chars URL-safe base64 (no pad). Well within
/// RFC 7636's 43-128 char range and well above the spec's 256-bit entropy
/// floor.
pub(super) fn random_verifier() -> String {
    let mut bytes = [0u8; 64];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `BASE64URL(SHA256(ASCII(verifier)))`.
pub(super) fn s256_challenge(verifier: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifier_is_base64url_no_pad_86_chars() {
        let v = random_verifier();
        // 64 bytes → ceil(64 / 3) * 4 = 88, minus 2 padding chars = 86.
        assert_eq!(v.len(), 86);
        assert!(!v.contains('='), "no padding");
        assert!(!v.contains('+'), "URL-safe (no +)");
        assert!(!v.contains('/'), "URL-safe (no /)");
        // RFC 7636 §4.1: verifier must be in [43, 128].
        assert!((43..=128).contains(&v.len()));
    }

    #[test]
    fn challenge_matches_rfc7636_example() {
        // RFC 7636 §B.1 sample vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(s256_challenge(verifier), expected);
    }

    #[test]
    fn distinct_verifiers_produce_distinct_challenges() {
        let v1 = random_verifier();
        let v2 = random_verifier();
        assert_ne!(s256_challenge(&v1), s256_challenge(&v2));
    }
}
