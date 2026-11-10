//! Public keys the binary trusts. The private half never lives here.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use pasetors::keys::AsymmetricKeyPair;
use pasetors::keys::Generate;
use pasetors::version4::V4;

use crate::token::LicenseError;
use crate::token::Signer;

/// Public key the binary uses to check a license, named by `kid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    pub kid: String,
    pub public_key: [u8; 32],
}

const EMBEDDED_KID: &str = "charter-license-1";

/// Base64 of the production public key baked into the binary.
const EMBEDDED_PUBLIC: &str = include_str!("../charter-license-1.pub");

/// Keys compiled into the binary.
///
/// # Errors
///
/// Returns an error when the embedded key is not a 32-byte public key.
pub fn embedded_keys() -> Result<Vec<TrustedKey>, LicenseError> {
    let public_key = decode_public(EMBEDDED_PUBLIC.trim())?;
    Ok(vec![TrustedKey {
        kid: EMBEDDED_KID.to_owned(),
        public_key,
    }])
}

/// Embedded keys, then any `CHARTER_LICENSE_TRUSTED_KEYS` entries.
///
/// The env value is `kid:base64,kid:base64`. A repeated `kid` replaces the
/// embedded key so a deployment can rotate without a rebuild.
///
/// # Errors
///
/// Returns an error when the embedded key or an env entry cannot be decoded.
pub fn trusted_keys(extra: Option<&str>) -> Result<Vec<TrustedKey>, LicenseError> {
    let mut keys = embedded_keys()?;
    if let Some(raw) = extra.filter(|value| !value.trim().is_empty()) {
        for entry in parse_trusted_keys(raw)? {
            if let Some(existing) = keys.iter_mut().find(|key| key.kid == entry.kid) {
                *existing = entry;
            } else {
                keys.push(entry);
            }
        }
    }
    Ok(keys)
}

/// Parse `kid:base64` pairs separated by commas.
///
/// # Errors
///
/// Returns an error when an entry is missing a colon or the key is not 32 bytes.
pub fn parse_trusted_keys(raw: &str) -> Result<Vec<TrustedKey>, LicenseError> {
    let mut keys = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((kid, key)) = part.split_once(':') else {
            return Err(LicenseError::Malformed);
        };
        if kid.is_empty() {
            return Err(LicenseError::Malformed);
        }
        keys.push(TrustedKey {
            kid: kid.to_owned(),
            public_key: decode_public(key.trim())?,
        });
    }
    Ok(keys)
}

/// Create a new signing key. Used by the license signer, not by `charter`.
///
/// # Errors
///
/// Returns an error when the operating system cannot supply random bytes.
pub fn generate_signer(kid: impl Into<String>) -> Result<Signer, LicenseError> {
    let pair = AsymmetricKeyPair::<V4>::generate().map_err(|_| LicenseError::Invalid)?;
    let secret = pair
        .secret
        .as_bytes()
        .try_into()
        .map_err(|_| LicenseError::Invalid)?;
    Signer::from_secret(kid.into(), secret)
}

fn decode_public(raw: &str) -> Result<[u8; 32], LicenseError> {
    let bytes = STANDARD
        .decode(raw.trim().as_bytes())
        .map_err(|_| LicenseError::Malformed)?;
    bytes.try_into().map_err(|_| LicenseError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_key_decodes() {
        let keys = embedded_keys().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].kid, "charter-license-1");
        assert_eq!(keys[0].public_key.len(), 32);
    }

    #[test]
    fn env_keys_can_replace_a_kid() {
        let keys = trusted_keys(Some(
            "charter-license-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        ))
        .unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].public_key, [0u8; 32]);
    }
}
