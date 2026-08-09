//! An in-process token issuer, so `charter dev` works without a real identity
//! provider. Its tokens go through the same [`Validator`] production uses.
//!
//! The keypair is generated in memory per process and never leaves it: there is
//! no discovery document and no JWKS endpoint, so a production server can't be
//! pointed at one of these by mistake. See `README.md`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use p256::SecretKey;
use p256::pkcs8::EncodePrivateKey;
use serde::Serialize;

use crate::error::{OidcError, Result};
use crate::validator::{OidcConfig, Validator};

/// Issuer name these tokens carry. Not a URL, because nothing can resolve it.
pub const DEV_ISSUER: &str = "charter-dev";

/// The `kid` on the single key a dev issuer holds.
const DEV_KEY_ID: &str = "charter-dev-key";

/// What gets signed. Mirrors the claims [`crate::Claims`] reads back.
#[derive(Debug, Serialize)]
struct DevClaims<'a> {
    iss: &'a str,
    sub: &'a str,
    aud: &'a str,
    exp: i64,
    iat: i64,
    email: &'a str,
    email_verified: bool,
    name: &'a str,
}

/// A local ES256 issuer. ES256 because generating a P-256 key is fast enough
/// to do on every process start.
pub struct DevIssuer {
    issuer: String,
    audience: String,
    key_id: String,
    encoding: EncodingKey,
    jwks: JwkSet,
}

impl DevIssuer {
    /// Generate a fresh keypair for the `charter-dev` issuer. The private key
    /// exists only in this value and cannot be exported.
    pub fn generate(audience: impl Into<String>) -> Result<Self> {
        Self::generate_for(DEV_ISSUER, audience, DEV_KEY_ID)
    }

    /// Generate an issuer using a custom issuer name and key id.
    ///
    /// Lets tests stand in for a real provider, and use two different key ids
    /// to simulate a key rotation.
    pub fn generate_for(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        key_id: impl Into<String>,
    ) -> Result<Self> {
        let issuer = issuer.into();
        let key_id = key_id.into();
        let secret = SecretKey::random(&mut rand_core::OsRng);

        let pkcs8 = secret
            .to_pkcs8_der()
            .map_err(|err| OidcError::KeysUnavailable(format!("dev key encoding failed: {err}")))?;
        let encoding = EncodingKey::from_ec_der(pkcs8.as_bytes());

        // `p256` emits only the curve point, but the validator also needs
        // `kid` to pick the key and `alg` to know how to use it.
        let mut jwk_json: serde_json::Value =
            serde_json::from_str(&secret.public_key().to_jwk_string()).map_err(|err| {
                OidcError::KeysUnavailable(format!("dev jwk did not parse: {err}"))
            })?;
        if let Some(obj) = jwk_json.as_object_mut() {
            obj.insert("kid".to_owned(), key_id.clone().into());
            obj.insert("alg".to_owned(), "ES256".into());
            obj.insert("use".to_owned(), "sig".into());
        }
        let jwk: Jwk = serde_json::from_value(jwk_json)
            .map_err(|err| OidcError::KeysUnavailable(format!("dev jwk is unusable: {err}")))?;

        Ok(Self {
            issuer: crate::normalize_issuer(&issuer),
            audience: audience.into(),
            key_id,
            encoding,
            jwks: JwkSet { keys: vec![jwk] },
        })
    }

    /// The public key set, for handing to a [`Validator`]. The only way these
    /// keys leave the process.
    #[must_use]
    pub const fn jwks(&self) -> &JwkSet {
        &self.jwks
    }

    #[must_use]
    pub fn audience(&self) -> &str {
        &self.audience
    }

    /// The `iss` this issuer stamps on its tokens.
    #[must_use]
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// A validator that accepts exactly this issuer's tokens, running the same
    /// checks production does.
    #[must_use]
    pub fn validator(&self) -> Validator {
        let mut config = OidcConfig::new(&self.issuer, self.audience.clone());
        // Keep the same ceiling as production, so the limit gets exercised here.
        config.max_token_lifetime = Duration::from_secs(60 * 60);
        Validator::with_static_keys(config, self.jwks.clone())
    }

    /// Mint a token for `subject`.
    ///
    /// `email_verified` is always true — whoever runs `charter dev` already
    /// controls the machine, so there is nothing to prove.
    pub fn mint(&self, subject: &str, email: &str, name: &str, ttl: Duration) -> Result<String> {
        let issued = unix_now();
        let claims = DevClaims {
            iss: &self.issuer,
            sub: subject,
            aud: &self.audience,
            exp: issued + i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX),
            iat: issued,
            email,
            email_verified: true,
            name,
        };

        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.key_id.clone());

        jsonwebtoken::encode(&header, &claims, &self.encoding)
            .map_err(|err| OidcError::Invalid(format!("dev token could not be signed: {err}")))
    }
}

impl std::fmt::Debug for DevIssuer {
    /// Hand-written so a stray `{:?}` can't print the private key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevIssuer")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .finish_non_exhaustive()
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_minted_token_validates_against_its_own_issuer() {
        let issuer = DevIssuer::generate("charter-control-plane").expect("generate");
        let token = issuer
            .mint("admin-1", "dev@local.host", "Dev", Duration::from_secs(300))
            .expect("mint");

        let claims = issuer.validator().verify(&token).await.expect("verify");

        assert_eq!(claims.sub, "admin-1");
        assert_eq!(claims.iss, DEV_ISSUER);
        assert_eq!(claims.verified_email(), Some("dev@local.host"));
    }

    /// Two processes issue tokens worthless to each other, even though both
    /// use the same issuer name.
    #[tokio::test]
    async fn another_issuers_token_is_rejected() {
        let mine = DevIssuer::generate("charter-control-plane").expect("generate");
        let theirs = DevIssuer::generate("charter-control-plane").expect("generate");

        let forged = theirs
            .mint("admin-1", "dev@local.host", "Dev", Duration::from_secs(300))
            .expect("mint");

        let err = mine
            .validator()
            .verify(&forged)
            .await
            .expect_err("a foreign key must not verify");
        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    /// A token meant for another application must not be accepted here.
    #[tokio::test]
    async fn a_token_for_another_audience_is_rejected() {
        let issuer = DevIssuer::generate("some-other-client").expect("generate");
        let token = issuer
            .mint("admin-1", "dev@local.host", "Dev", Duration::from_secs(300))
            .expect("mint");

        let mut config = OidcConfig::new(DEV_ISSUER, "charter-control-plane");
        config.max_token_lifetime = Duration::from_secs(3600);
        let validator = Validator::with_static_keys(config, issuer.jwks().clone());

        let err = validator
            .verify(&token)
            .await
            .expect_err("wrong audience must be rejected");
        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    /// `exp` has one-second resolution, so a zero-TTL token stays valid for the
    /// rest of the second it was minted in. Hence the real sleep, with the skew
    /// allowance set to zero to keep the wait short.
    #[tokio::test]
    async fn an_expired_token_is_rejected() {
        let issuer = DevIssuer::generate("charter-control-plane").expect("generate");
        let token = issuer
            .mint("admin-1", "dev@local.host", "Dev", Duration::ZERO)
            .expect("mint");
        tokio::time::sleep(Duration::from_millis(1_100)).await;

        let mut config = OidcConfig::new(DEV_ISSUER, "charter-control-plane");
        config.leeway = Duration::ZERO;
        let validator = Validator::with_static_keys(config, issuer.jwks().clone());

        let err = validator
            .verify(&token)
            .await
            .expect_err("an expired token must be rejected");
        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    /// A wrong issuer must fail even when the signature itself checks out.
    #[tokio::test]
    async fn a_mismatched_issuer_is_rejected() {
        let issuer = DevIssuer::generate("charter-control-plane").expect("generate");
        let token = issuer
            .mint("admin-1", "dev@local.host", "Dev", Duration::from_secs(300))
            .expect("mint");

        let config = OidcConfig::new(
            "https://real-idp.test/realms/charter",
            "charter-control-plane",
        );
        let validator = Validator::with_static_keys(config, issuer.jwks().clone());

        let err = validator
            .verify(&token)
            .await
            .expect_err("a mismatched issuer must be rejected");
        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    #[test]
    fn debug_output_carries_no_key_material() {
        let issuer = DevIssuer::generate("charter-control-plane").expect("generate");
        let rendered = format!("{issuer:?}");
        assert!(rendered.contains("charter-dev"));
        assert!(!rendered.contains("BEGIN"), "no PEM in debug output");
    }
}
