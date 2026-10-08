//! Short-lived PASETO v4.local access tokens for `/v1`.
//!
//! Opaque sessions and `crt_` API keys remain the long-lived refresh material.
//! These tokens pack identity claims plus `tv` so the data plane can authenticate
//! without a separate user/key lookup.

use std::time::Duration;

use chrono::{DateTime, Utc};
use pasetors::claims::{Claims, ClaimsValidationRules};
use pasetors::keys::SymmetricKey;
use pasetors::token::UntrustedToken;
use pasetors::version4::V4;
use pasetors::{Local, local};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Default access-token lifetime when `ACCESS_TOKEN_TTL_SECONDS` is unset.
pub const DEFAULT_ACCESS_TOKEN_TTL_SECS: u64 = 900;

/// PASETO v4.local tokens always start with this prefix.
const V4_LOCAL_PREFIX: &str = "v4.local.";

/// How the access token was minted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethodClaim {
    Session,
    ApiKey,
}

impl AuthMethodClaim {
    /// Wire value stored in the `amr` claim.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::ApiKey => "api_key",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "session" => Some(Self::Session),
            "api_key" => Some(Self::ApiKey),
            _ => None,
        }
    }
}

/// Claims packed into a Charter access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessClaims {
    pub user_id: Uuid,
    pub role: Option<String>,
    pub label: String,
    pub token_version: i64,
    pub expires_at: DateTime<Utc>,
    pub amr: AuthMethodClaim,
    pub kid: Option<Uuid>,
    pub sid: Option<Uuid>,
}

/// Inputs required to mint an access token.
#[derive(Debug, Clone)]
pub struct MintInput<'a> {
    pub user_id: Uuid,
    pub role: Option<&'a str>,
    pub label: &'a str,
    pub token_version: i64,
    pub amr: AuthMethodClaim,
    pub kid: Option<Uuid>,
    pub sid: Option<Uuid>,
}

/// True when `token` looks like a PASETO v4.local string.
#[must_use]
pub fn looks_like_access_token(token: &str) -> bool {
    token.starts_with(V4_LOCAL_PREFIX)
}

/// Build a v4.local key from 32 raw bytes.
///
/// # Errors
///
/// Returns an error when `bytes` is not exactly 32 bytes.
pub fn key_from_bytes(bytes: &[u8]) -> Result<SymmetricKey<V4>, pasetors::errors::Error> {
    SymmetricKey::<V4>::from(bytes)
}

/// Derive a 32-byte v4.local key from arbitrary secret material (e.g. the
/// cookie signing key) so deployments can omit a separate `TOKEN_SIGNING_KEY`.
#[must_use]
pub fn derive_token_key(secret: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(secret);
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

/// Mint a PASETO v4.local access token.
///
/// # Errors
///
/// Returns a pasetors error when claims cannot be built or encryption fails.
pub fn mint(
    key: &SymmetricKey<V4>,
    ttl: Duration,
    input: &MintInput<'_>,
) -> Result<String, pasetors::errors::Error> {
    let mut claims = Claims::new_expires_in(&ttl)?;
    claims.subject(&input.user_id.to_string())?;
    claims.add_additional("tv", input.token_version)?;
    claims.add_additional("label", input.label)?;
    claims.add_additional("amr", input.amr.as_str())?;
    if let Some(role) = input.role.filter(|role| !role.is_empty()) {
        claims.add_additional("role", role)?;
    }
    if let Some(kid) = input.kid {
        claims.add_additional("kid", kid.to_string())?;
    }
    if let Some(sid) = input.sid {
        claims.add_additional("sid", sid.to_string())?;
    }
    local::encrypt(key, &claims, None, None)
}

/// Verify a PASETO and extract Charter claims. Rejects expired tokens via
/// pasetors' default `exp` validation.
///
/// # Errors
///
/// Returns [`AccessTokenError`] when the token is malformed, invalid, or expired.
pub fn verify(key: &SymmetricKey<V4>, token: &str) -> Result<AccessClaims, AccessTokenError> {
    if !looks_like_access_token(token) {
        return Err(AccessTokenError::Malformed);
    }
    let untrusted =
        UntrustedToken::<Local, V4>::try_from(token).map_err(|_| AccessTokenError::Invalid)?;
    let trusted = local::decrypt(key, &untrusted, &ClaimsValidationRules::new(), None, None)
        .map_err(|err| match err {
            pasetors::errors::Error::ClaimValidation(_) => AccessTokenError::Expired,
            pasetors::errors::Error::TokenFormat
            | pasetors::errors::Error::Base64
            | pasetors::errors::Error::TokenValidation
            | pasetors::errors::Error::Key
            | pasetors::errors::Error::Encryption
            | pasetors::errors::Error::Csprng
            | pasetors::errors::Error::LossyConversion
            | pasetors::errors::Error::EmptyPayload
            | pasetors::errors::Error::InvalidClaim
            | pasetors::errors::Error::ClaimInvalidUtf8
            | pasetors::errors::Error::ClaimInvalidJson
            | pasetors::errors::Error::PaserkParsing
            | pasetors::errors::Error::Signing
            | pasetors::errors::Error::PublicKeyConversion
            | pasetors::errors::Error::KeyGeneration
            | pasetors::errors::Error::PayloadInvalidUtf8
            | pasetors::errors::Error::FooterParsing => AccessTokenError::Invalid,
        })?;
    let claims = trusted
        .payload_claims()
        .ok_or(AccessTokenError::Malformed)?;
    parse_claims(claims)
}

fn parse_claims(claims: &Claims) -> Result<AccessClaims, AccessTokenError> {
    let user_id = claim_str(claims, "sub")
        .and_then(|raw| Uuid::parse_str(raw).ok())
        .ok_or(AccessTokenError::Malformed)?;
    let label = claim_str(claims, "label").unwrap_or("").to_owned();
    let role = claim_str(claims, "role").map(str::to_owned);
    let token_version = claim_i64(claims, "tv").ok_or(AccessTokenError::Malformed)?;
    let amr = claim_str(claims, "amr")
        .and_then(AuthMethodClaim::parse)
        .ok_or(AccessTokenError::Malformed)?;
    let expires_at = claim_str(claims, "exp")
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .ok_or(AccessTokenError::Malformed)?;
    let kid = claim_str(claims, "kid").and_then(|raw| Uuid::parse_str(raw).ok());
    let sid = claim_str(claims, "sid").and_then(|raw| Uuid::parse_str(raw).ok());
    Ok(AccessClaims {
        user_id,
        role,
        label,
        token_version,
        expires_at,
        amr,
        kid,
        sid,
    })
}

fn claim_str<'a>(claims: &'a Claims, name: &str) -> Option<&'a str> {
    claims.get_claim(name).and_then(Value::as_str)
}

fn claim_i64(claims: &Claims, name: &str) -> Option<i64> {
    claims.get_claim(name).and_then(|value| match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    })
}

/// Why verification failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessTokenError {
    /// Not a v4.local token, or required claims missing.
    Malformed,
    /// Cryptographic verification failed.
    Invalid,
    /// Signature ok but `exp` (or related registered claim) failed.
    Expired,
}

#[cfg(test)]
mod tests {
    use super::*;
    use pasetors::keys::Generate;

    fn test_key() -> SymmetricKey<V4> {
        SymmetricKey::<V4>::generate().unwrap()
    }

    fn mint_input() -> MintInput<'static> {
        MintInput {
            user_id: Uuid::nil(),
            role: Some("editor"),
            label: "Ada",
            token_version: 3,
            amr: AuthMethodClaim::Session,
            kid: None,
            sid: Some(Uuid::from_u128(1)),
        }
    }

    #[test]
    fn looks_like_access_token_detects_v4_local() {
        assert!(looks_like_access_token("v4.local.abc"));
        assert!(!looks_like_access_token("crt_abc"));
        assert!(!looks_like_access_token(""));
    }

    #[test]
    fn mint_and_verify_round_trips_claims() {
        let key = test_key();
        let token = mint(&key, Duration::from_secs(60), &mint_input()).unwrap();
        assert!(looks_like_access_token(&token));
        let claims = verify(&key, &token).unwrap();
        assert_eq!(claims.user_id, Uuid::nil());
        assert_eq!(claims.role.as_deref(), Some("editor"));
        assert_eq!(claims.label, "Ada");
        assert_eq!(claims.token_version, 3);
        assert_eq!(claims.amr, AuthMethodClaim::Session);
        assert_eq!(claims.sid, Some(Uuid::from_u128(1)));
        assert!(claims.kid.is_none());
    }

    #[test]
    fn expired_token_is_rejected() {
        let key = test_key();
        let token = mint(&key, Duration::from_secs(0), &mint_input()).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(verify(&key, &token), Err(AccessTokenError::Expired));
    }

    #[test]
    fn wrong_key_is_invalid() {
        let token = mint(&test_key(), Duration::from_secs(60), &mint_input()).unwrap();
        assert_eq!(verify(&test_key(), &token), Err(AccessTokenError::Invalid));
    }

    #[test]
    fn derive_token_key_is_stable_and_32_bytes() {
        let a = derive_token_key(b"secret-material");
        let b = derive_token_key(b"secret-material");
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        assert_ne!(a, derive_token_key(b"other"));
    }

    #[test]
    fn api_key_mint_packs_kid_and_amr() {
        let key = test_key();
        let kid = Uuid::from_u128(42);
        let token = mint(
            &key,
            Duration::from_secs(60),
            &MintInput {
                user_id: Uuid::from_u128(7),
                role: Some("reader"),
                label: "Svc",
                token_version: 1,
                amr: AuthMethodClaim::ApiKey,
                kid: Some(kid),
                sid: None,
            },
        )
        .unwrap();
        let claims = verify(&key, &token).unwrap();
        assert_eq!(claims.amr, AuthMethodClaim::ApiKey);
        assert_eq!(claims.kid, Some(kid));
        assert!(claims.sid.is_none());
    }
}
