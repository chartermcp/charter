//! Opaque token generation. Session cookies and API keys are 32 random bytes
//! emitted as URL-safe base64 (no padding). The cookie is stored both as a row
//! in `session.token` and as the value of the signed `snaapi_auth_session_token`
//! cookie.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;

/// 32 random bytes (256 bits of entropy), URL-safe base64, no padding.
/// Length is 43 characters.
pub fn random_session_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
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
}
