//! Token validation. One code path, whether the keys came from a real identity
//! provider or from `charter dev`'s in-memory issuer.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use tokio::sync::RwLock;

use crate::claims::Claims;
use crate::error::{OidcError, Result};
use crate::keys::{CachedJwks, KeySource, fetch_jwks};

/// Signature algorithms Charter accepts. Fixed here rather than taken from the
/// token, so a caller can't pick their own.
///
/// Public-key only. An HMAC entry would let someone sign a token with the
/// issuer's public key — which they also have — and have it verify.
pub const ALLOWED_ALGORITHMS: &[Algorithm] = &[Algorithm::RS256, Algorithm::ES256];

/// Everything needed to check a token.
#[derive(Debug, Clone)]
pub struct OidcConfig {
    /// Expected `iss`, compared exactly. Normalized at construction.
    pub issuer: String,
    /// Expected `aud`. Without it, a token issued for some other application on
    /// the same provider would be accepted here.
    pub audience: String,
    /// How long a fetched key set is served before a refresh is attempted.
    pub jwks_refresh_interval: Duration,
    /// Minimum gap between forced refreshes. An unknown key id triggers one, so
    /// this limits how hard bad tokens can make us hammer the provider.
    pub forced_refresh_cooldown: Duration,
    /// How long cached keys may keep being used while refreshes are failing.
    /// Past this they are refused, so a withdrawn key can't be trusted forever.
    pub max_key_staleness: Duration,
    /// Longest token lifetime accepted, whatever `exp` the issuer set.
    pub max_token_lifetime: Duration,
    /// Clock-skew allowance on `exp`/`nbf`/`iat`. Not configurable — a generous
    /// value here is its own weakness.
    pub leeway: Duration,
}

impl OidcConfig {
    /// Build a config, trimming any trailing slash from the issuer so it still
    /// matches exactly.
    #[must_use]
    pub fn new(issuer: &str, audience: impl Into<String>) -> Self {
        Self {
            issuer: crate::normalize_issuer(issuer),
            audience: audience.into(),
            jwks_refresh_interval: Duration::from_secs(900),
            forced_refresh_cooldown: Duration::from_secs(10),
            max_key_staleness: Duration::from_secs(24 * 60 * 60),
            max_token_lifetime: Duration::from_secs(60 * 60),
            leeway: Duration::from_secs(60),
        }
    }
}

/// Cached keys plus the last fetch attempt, for the refresh cooldown.
#[derive(Default)]
struct KeyState {
    cached: Option<CachedJwks>,
    last_attempt: Option<Instant>,
}

/// Validates access tokens for one issuer.
pub struct Validator {
    config: OidcConfig,
    source: KeySource,
    state: RwLock<KeyState>,
}

impl Validator {
    /// A validator that fetches the issuer's keys over the network.
    #[must_use]
    pub fn discovering(config: OidcConfig, http: reqwest::Client) -> Self {
        Self {
            config,
            source: KeySource::Discovery(http),
            state: RwLock::new(KeyState::default()),
        }
    }

    /// A validator over a fixed set of keys, for `charter dev`.
    #[must_use]
    pub fn with_static_keys(config: OidcConfig, jwks: JwkSet) -> Self {
        Self {
            config,
            source: KeySource::Static(Box::new(jwks)),
            state: RwLock::new(KeyState::default()),
        }
    }

    #[must_use]
    pub const fn config(&self) -> &OidcConfig {
        &self.config
    }

    /// Check `token` and return its claims.
    ///
    /// The algorithm is checked first, before any key is fetched, so an
    /// attacker-chosen one never reaches the signature check.
    pub async fn verify(&self, token: &str) -> Result<Claims> {
        let header =
            decode_header(token).map_err(|err| OidcError::MalformedToken(err.to_string()))?;

        if !ALLOWED_ALGORITHMS.contains(&header.alg) {
            return Err(OidcError::UnsupportedAlgorithm(header.alg));
        }

        let kid = header.kid.ok_or(OidcError::MissingKeyId)?;
        let jwk = self.key_for(&kid).await?;

        let key = DecodingKey::from_jwk(&jwk)
            .map_err(|err| OidcError::KeysUnavailable(format!("unusable jwk: {err}")))?;

        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.leeway = self.config.leeway.as_secs();
        // `jsonwebtoken` defaults this to false, so a future-dated `nbf` would
        // otherwise pass unchecked. `leeway` above applies to it the same way
        // it applies to `exp`. Left out of `set_required_spec_claims`: `nbf`
        // is optional per spec, and issuers that omit it shouldn't fail here.
        validation.validate_nbf = true;
        // These are only checked when listed as required; without this a token
        // missing them entirely would pass.
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);

        let data = decode::<Claims>(token, &key, &validation)
            .map_err(|err| OidcError::Invalid(err.to_string()))?;

        self.check_lifetime(&data.claims)?;
        Ok(data.claims)
    }

    /// Reject a token that is valid for longer than we allow, however long the
    /// issuer said.
    fn check_lifetime(&self, claims: &Claims) -> Result<()> {
        let max = self.config.max_token_lifetime.as_secs();
        let start = claims.iat.unwrap_or_else(unix_now);
        // `checked_sub` + the `> 0` filter, rather than `saturating_sub`, so a
        // token with `iat` after `exp` is rejected instead of silently
        // clamping to a "lifetime" of zero and skipping the cap below.
        let lifetime = claims
            .exp
            .checked_sub(start)
            .filter(|&l| l > 0)
            .ok_or_else(|| OidcError::Invalid("exp is not after iat".to_owned()))?;

        if u64::try_from(lifetime).unwrap_or(u64::MAX) > max {
            return Err(OidcError::LifetimeTooLong {
                actual: lifetime,
                max,
            });
        }
        Ok(())
    }

    /// Find the key with this id, refreshing if we don't have it.
    async fn key_for(&self, kid: &str) -> Result<Jwk> {
        // A fixed key set has nothing to refresh, so a miss is final.
        if let KeySource::Static(jwks) = &self.source {
            return jwks
                .find(kid)
                .cloned()
                .ok_or_else(|| OidcError::UnknownKeyId(kid.to_owned()));
        }

        if let Some(jwk) = self.cached_key(kid).await {
            return Ok(jwk);
        }

        self.refresh().await?;

        self.cached_key_allowing_stale(kid)
            .await
            .ok_or_else(|| OidcError::UnknownKeyId(kid.to_owned()))
    }

    /// The cache's age, and the key for `kid` if it holds one.
    ///
    /// Both callers below go through this, so the read lock is taken in one
    /// place and released immediately rather than blocking a refresh.
    async fn snapshot(&self, kid: &str) -> (Option<Duration>, Option<Jwk>) {
        let state = self.state.read().await;
        state.cached.as_ref().map_or((None, None), |cached| {
            (Some(cached.age()), cached.jwks.find(kid).cloned())
        })
    }

    /// A cached key, if the cache is fresh and has this id.
    async fn cached_key(&self, kid: &str) -> Option<Jwk> {
        let (age, jwk) = self.snapshot(kid).await;
        (age? <= self.config.jwks_refresh_interval)
            .then_some(jwk)
            .flatten()
    }

    /// A cached key, tolerating a cache up to `max_key_staleness` old.
    ///
    /// Used after a failed refresh, so a provider outage doesn't take the
    /// control plane down with it.
    async fn cached_key_allowing_stale(&self, kid: &str) -> Option<Jwk> {
        let (age, jwk) = self.snapshot(kid).await;

        let age = age?;
        if age > self.config.max_key_staleness {
            tracing::warn!(
                age_secs = age.as_secs(),
                "cached signing keys exceeded the staleness ceiling; refusing to use them",
            );
            return None;
        }
        jwk
    }

    /// Fetch a fresh key set, unless the cooldown says otherwise.
    ///
    /// Holds the write lock across the fetch so that concurrent callers queue up
    /// behind one request instead of all sending their own.
    async fn refresh(&self) -> Result<()> {
        let KeySource::Discovery(http) = &self.source else {
            return Ok(());
        };

        let mut state = self.state.write().await;

        if let Some(last) = state.last_attempt
            && last.elapsed() < self.config.forced_refresh_cooldown
        {
            tracing::debug!("jwks refresh suppressed by cooldown");
            return Ok(());
        }
        state.last_attempt = Some(Instant::now());

        match fetch_jwks(http, &self.config.issuer).await {
            Ok(jwks) => {
                state.cached = Some(CachedJwks {
                    jwks,
                    fetched_at: Instant::now(),
                });
                Ok(())
            }
            Err(err) => {
                // Survivable if we still have keys cached; the caller decides
                // whether they are too old to use.
                tracing::warn!(error = %err, "jwks refresh failed");
                if state.cached.is_some() {
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }
}

/// Seconds since the Unix epoch. A clock set before 1970 reads as 0.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Rejections that happen while reading the header, before any key is needed.
/// Signature, `iss`, `aud`, and expiry are covered where real signed tokens are
/// available: `dev_issuer` and the integration suite.
#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use jsonwebtoken::{EncodingKey, Header};
    use p256::SecretKey;
    use p256::pkcs8::EncodePrivateKey;

    use super::*;

    /// Sign `claims` with a fresh ES256 key and return the token plus the JWK
    /// set a `Validator` needs to check it.
    ///
    /// Duplicates a slice of `dev_issuer`'s key setup because
    /// `DevIssuer::mint` has no way to set `nbf`, which is exactly what the
    /// `nbf` test below needs control over.
    fn sign_es256(kid: &str, claims: &serde_json::Value) -> (String, JwkSet) {
        let secret = SecretKey::random(&mut rand_core::OsRng);
        let pkcs8 = secret.to_pkcs8_der().expect("pkcs8 encode");
        let encoding = EncodingKey::from_ec_der(pkcs8.as_bytes());

        let mut jwk_json: serde_json::Value =
            serde_json::from_str(&secret.public_key().to_jwk_string()).expect("jwk json");
        if let Some(obj) = jwk_json.as_object_mut() {
            obj.insert("kid".to_owned(), kid.into());
            obj.insert("alg".to_owned(), "ES256".into());
            obj.insert("use".to_owned(), "sig".into());
        }
        let jwk: Jwk = serde_json::from_value(jwk_json).expect("jwk");

        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(kid.to_owned());
        let token = jsonwebtoken::encode(&header, claims, &encoding).expect("sign");

        (token, JwkSet { keys: vec![jwk] })
    }

    fn validator() -> Validator {
        Validator::with_static_keys(
            OidcConfig::new("https://idp.test/realms/charter", "charter"),
            JwkSet { keys: vec![] },
        )
    }

    /// Hand-assemble a token with a header the encoder would refuse to write.
    fn token_with_header(header: &serde_json::Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(header.to_string());
        let payload = URL_SAFE_NO_PAD.encode(
            serde_json::json!({
                "iss": "https://idp.test/realms/charter",
                "sub": "attacker",
                "aud": "charter",
                "exp": unix_now() + 300,
            })
            .to_string(),
        );
        format!("{header}.{payload}.")
    }

    /// A token with no signature at all, claiming `alg: none`.
    #[tokio::test]
    async fn rejects_an_unsecured_token() {
        let token = token_with_header(&serde_json::json!({ "alg": "none", "typ": "JWT" }));

        let err = validator().verify(&token).await.expect_err("must reject");

        assert!(
            matches!(err, OidcError::MalformedToken(_)),
            "expected a header-parse failure, got {err:?}"
        );
    }

    /// A shared-secret algorithm, which would let the issuer's public key be
    /// used to sign.
    #[tokio::test]
    async fn rejects_a_symmetric_algorithm() {
        for alg in ["HS256", "HS384", "HS512"] {
            let token = token_with_header(&serde_json::json!({ "alg": alg, "kid": "k1" }));

            let err = validator().verify(&token).await.expect_err("must reject");

            assert!(
                matches!(err, OidcError::UnsupportedAlgorithm(_)),
                "{alg} should be refused by the allow-list, got {err:?}"
            );
        }
    }

    /// Without a key id we'd have to try every key, including retired ones.
    #[tokio::test]
    async fn rejects_a_token_with_no_key_id() {
        let token = token_with_header(&serde_json::json!({ "alg": "RS256", "typ": "JWT" }));

        let err = validator().verify(&token).await.expect_err("must reject");

        assert!(
            matches!(err, OidcError::MissingKeyId),
            "expected MissingKeyId, got {err:?}"
        );
    }

    /// A good header still fails when no key matches.
    #[tokio::test]
    async fn rejects_an_unknown_key_id() {
        let token = token_with_header(&serde_json::json!({ "alg": "RS256", "kid": "nope" }));

        let err = validator().verify(&token).await.expect_err("must reject");

        assert!(
            matches!(err, OidcError::UnknownKeyId(kid) if kid == "nope"),
            "expected UnknownKeyId"
        );
    }

    #[tokio::test]
    async fn rejects_a_token_that_is_not_a_jws_at_all() {
        let err = validator()
            .verify("not-a-token")
            .await
            .expect_err("must reject");

        assert!(matches!(err, OidcError::MalformedToken(_)));
    }

    #[test]
    fn the_allow_list_is_asymmetric_only() {
        for alg in ALLOWED_ALGORITHMS {
            assert!(
                !format!("{alg:?}").starts_with("HS"),
                "{alg:?} is symmetric and must not be accepted"
            );
        }
    }

    /// Refused for its lifetime alone, with every other check passing.
    #[test]
    fn rejects_a_lifetime_longer_than_configured() {
        let v = validator();
        let issued = unix_now();
        let claims: Claims = serde_json::from_value(serde_json::json!({
            "iss": "https://idp.test/realms/charter",
            "sub": "abc",
            "iat": issued,
            "exp": issued + 60 * 60 * 24 * 365,
        }))
        .expect("claims");

        let err = v.check_lifetime(&claims).expect_err("must reject");

        assert!(matches!(err, OidcError::LifetimeTooLong { .. }), "{err:?}");
    }

    /// `iat` after `exp` must not saturate to a zero lifetime and pass.
    #[test]
    fn rejects_a_token_whose_iat_is_after_its_exp() {
        let v = validator();
        let issued = unix_now();
        let claims: Claims = serde_json::from_value(serde_json::json!({
            "iss": "https://idp.test/realms/charter",
            "sub": "abc",
            "iat": issued,
            "exp": issued - 60,
        }))
        .expect("claims");

        let err = v.check_lifetime(&claims).expect_err("must reject");

        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    #[test]
    fn accepts_a_lifetime_within_the_limit() {
        let v = validator();
        let issued = unix_now();
        let claims: Claims = serde_json::from_value(serde_json::json!({
            "iss": "https://idp.test/realms/charter",
            "sub": "abc",
            "iat": issued,
            "exp": issued + 300,
        }))
        .expect("claims");

        assert!(v.check_lifetime(&claims).is_ok());
    }

    /// A token that isn't valid yet must not be accepted just because its
    /// signature and every other claim check out.
    #[tokio::test]
    async fn rejects_token_with_future_nbf() {
        let issuer = "https://idp.test/realms/charter";
        let claims = serde_json::json!({
            "iss": issuer,
            "sub": "abc",
            "aud": "charter",
            "exp": unix_now() + 600,
            "nbf": unix_now() + 300,
        });
        let (token, jwks) = sign_es256("k1", &claims);

        let mut config = OidcConfig::new(issuer, "charter");
        config.leeway = Duration::ZERO;
        let v = Validator::with_static_keys(config, jwks);

        let err = v
            .verify(&token)
            .await
            .expect_err("a not-yet-valid token must be rejected");
        assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
    }

    /// `leeway` covers `nbf` the same way it covers `exp`, so a token that
    /// only just became valid is still accepted.
    #[tokio::test]
    async fn accepts_token_with_nbf_within_leeway() {
        let issuer = "https://idp.test/realms/charter";
        let claims = serde_json::json!({
            "iss": issuer,
            "sub": "abc",
            "aud": "charter",
            "exp": unix_now() + 600,
            "nbf": unix_now() + 30,
        });
        let (token, jwks) = sign_es256("k1", &claims);

        let mut config = OidcConfig::new(issuer, "charter");
        config.leeway = Duration::from_secs(60);
        let v = Validator::with_static_keys(config, jwks);

        assert!(v.verify(&token).await.is_ok());
    }
}
