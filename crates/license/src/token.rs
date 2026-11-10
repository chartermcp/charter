//! Issue and check PASETO v4.public license tokens.

use std::collections::BTreeSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::DateTime;
use chrono::SecondsFormat;
use chrono::Utc;
use pasetors::Public;
use pasetors::claims::Claims;
use pasetors::footer::Footer;
use pasetors::keys::AsymmetricPublicKey;
use pasetors::keys::AsymmetricSecretKey;
use pasetors::public;
use pasetors::token::UntrustedToken;
use pasetors::version4::PublicToken;
use pasetors::version4::V4;
use serde_json::Value;

use crate::keys::TrustedKey;

/// Claim that marks a token as a Charter license, not some other PASETO.
pub(crate) const ISSUER: &str = "charter-license";

/// Why a license key was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LicenseError {
    /// Not a v4.public token, or a claim is the wrong shape.
    #[error("license key is not a v4.public token")]
    Malformed,
    /// The signature does not match a trusted key.
    #[error("license key signature is not valid")]
    Invalid,
    /// The footer names a key this binary does not trust.
    #[error("license key was signed by an unknown key")]
    UnknownKey,
    /// Before `nbf`, or after `grace_until`.
    #[error("license key is outside its validity window")]
    Expired,
    /// Signed by a trusted key, but not a Charter license.
    #[error("license key is not a Charter license")]
    WrongPurpose,
    /// A required claim is missing.
    #[error("license key is missing a required claim")]
    MissingClaim,
}

/// Paid capability named by a license.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Feature {
    Console,
    Organizations,
    Invitations,
    Sso,
}

impl Feature {
    /// Claim string stored in the token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::Organizations => "organizations",
            Self::Invitations => "invitations",
            Self::Sso => "sso",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "console" => Some(Self::Console),
            "organizations" => Some(Self::Organizations),
            "invitations" => Some(Self::Invitations),
            "sso" => Some(Self::Sso),
            _ => None,
        }
    }
}

/// A license whose signature and dates checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub license_id: String,
    pub user_id: String,
    pub email: String,
    pub org_id: Option<String>,
    pub plan: String,
    pub features: BTreeSet<Feature>,
    pub exp: DateTime<Utc>,
    pub grace_until: DateTime<Utc>,
    pub kid: String,
    pub token: String,
}

impl Verified {
    /// Whether this license turns `feature` on.
    #[must_use]
    pub fn allows(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }
}

/// Values the signer puts in a new license.
pub struct IssueInput<'a> {
    pub license_id: &'a str,
    pub user_id: &'a str,
    pub email: &'a str,
    pub org_id: Option<&'a str>,
    pub plan: &'a str,
    /// When set, these are the only features. When omitted, `plan` decides.
    pub features: Option<&'a [Feature]>,
    pub not_before: DateTime<Utc>,
    pub exp: DateTime<Utc>,
    pub grace_until: DateTime<Utc>,
}

/// Private key that can create license tokens. Not linked into customer commands.
pub struct Signer {
    kid: String,
    secret: [u8; 64],
    public_key: [u8; 32],
}

impl Signer {
    /// Rebuild a signer from the 64-byte secret (`seed || public key`).
    ///
    /// # Errors
    ///
    /// Returns an error when `secret` is not a v4 secret key.
    pub fn from_secret(kid: String, secret: [u8; 64]) -> Result<Self, LicenseError> {
        let public_key: [u8; 32] = secret[32..].try_into().map_err(|_| LicenseError::Invalid)?;
        AsymmetricSecretKey::<V4>::from(&secret).map_err(|_| LicenseError::Invalid)?;
        AsymmetricPublicKey::<V4>::from(&public_key).map_err(|_| LicenseError::Invalid)?;
        Ok(Self {
            kid,
            secret,
            public_key,
        })
    }

    /// Base64 of the 64-byte secret, for `CHARTER_LICENSE_SIGNING_KEY`.
    #[must_use]
    pub fn secret_b64(&self) -> String {
        STANDARD.encode(self.secret)
    }

    /// Base64 of the public key, for `CHARTER_LICENSE_TRUSTED_KEYS`.
    #[must_use]
    pub fn public_b64(&self) -> String {
        STANDARD.encode(self.public_key)
    }

    /// The public half, under this signer's `kid`.
    #[must_use]
    pub fn trusted_key(&self) -> TrustedKey {
        TrustedKey {
            kid: self.kid.clone(),
            public_key: self.public_key,
        }
    }

    fn secret_key(&self) -> Result<AsymmetricSecretKey<V4>, LicenseError> {
        AsymmetricSecretKey::<V4>::from(&self.secret).map_err(|_| LicenseError::Invalid)
    }
}

/// Sign a license token.
///
/// # Errors
///
/// Returns an error when the claims cannot be encoded.
pub fn issue(signer: &Signer, input: &IssueInput<'_>) -> Result<String, LicenseError> {
    let mut claims = Claims::new().map_err(|_| LicenseError::Invalid)?;
    claims
        .subject(input.user_id)
        .map_err(|_| LicenseError::Invalid)?;
    claims.issuer(ISSUER).map_err(|_| LicenseError::Invalid)?;
    claims
        .not_before(&stamp(input.not_before))
        .map_err(|_| LicenseError::Invalid)?;
    claims
        .expiration(&stamp(input.exp))
        .map_err(|_| LicenseError::Invalid)?;
    claims
        .add_additional("license_id", input.license_id)
        .map_err(|_| LicenseError::Invalid)?;
    claims
        .add_additional("email", input.email)
        .map_err(|_| LicenseError::Invalid)?;
    claims
        .add_additional("plan", input.plan)
        .map_err(|_| LicenseError::Invalid)?;
    claims
        .add_additional("grace_until", stamp(input.grace_until))
        .map_err(|_| LicenseError::Invalid)?;
    if let Some(org_id) = input.org_id {
        claims
            .add_additional("org_id", org_id)
            .map_err(|_| LicenseError::Invalid)?;
    }
    if let Some(features) = input.features {
        let names: Vec<&str> = features.iter().map(|feature| feature.as_str()).collect();
        claims
            .add_additional("features", Value::from(names))
            .map_err(|_| LicenseError::Invalid)?;
    }
    let mut footer = Footer::new();
    let footer_json = format!(r#"{{"kid":"{}"}}"#, signer.kid);
    footer
        .parse_bytes(footer_json.as_bytes())
        .map_err(|_| LicenseError::Invalid)?;
    let secret = signer.secret_key()?;
    public::sign(&secret, &claims, Some(&footer), None).map_err(|_| LicenseError::Invalid)
}

/// Check `token` against `keys` at `now`.
///
/// A token is still valid after `exp` until `grace_until`. A bad signature or
/// a missing key does not panic. The caller decides to stay on the free tier.
///
/// # Errors
///
/// Returns an error when the token is not a current Charter license.
pub fn verify(
    token: &str,
    keys: &[TrustedKey],
    now: DateTime<Utc>,
) -> Result<Verified, LicenseError> {
    if !token.starts_with(PublicToken::HEADER) {
        return Err(LicenseError::Malformed);
    }
    let untrusted =
        UntrustedToken::<Public, V4>::try_from(token).map_err(|_| LicenseError::Malformed)?;
    let kid = footer_kid(untrusted.untrusted_footer())?;
    let Some(key) = keys.iter().find(|key| key.kid == kid) else {
        return Err(LicenseError::UnknownKey);
    };
    let public_key =
        AsymmetricPublicKey::<V4>::from(&key.public_key).map_err(|_| LicenseError::Invalid)?;
    let trusted = PublicToken::verify(&public_key, &untrusted, None, None)
        .map_err(|_| LicenseError::Invalid)?;
    let payload = trusted.payload();
    let claims: Value = serde_json::from_str(payload).map_err(|_| LicenseError::Malformed)?;
    parse_verified(token, &kid, &claims, now)
}

fn footer_kid(footer: &[u8]) -> Result<String, LicenseError> {
    if footer.is_empty() {
        return Err(LicenseError::UnknownKey);
    }
    let value: Value = serde_json::from_slice(footer).map_err(|_| LicenseError::Malformed)?;
    value
        .get("kid")
        .and_then(Value::as_str)
        .filter(|kid| !kid.is_empty())
        .map(str::to_owned)
        .ok_or(LicenseError::UnknownKey)
}

fn parse_verified(
    token: &str,
    kid: &str,
    claims: &Value,
    now: DateTime<Utc>,
) -> Result<Verified, LicenseError> {
    let iss = claim_str(claims, "iss").ok_or(LicenseError::MissingClaim)?;
    if iss != ISSUER {
        return Err(LicenseError::WrongPurpose);
    }
    let user_id = claim_str(claims, "sub")
        .ok_or(LicenseError::MissingClaim)?
        .to_owned();
    let email = claim_str(claims, "email")
        .ok_or(LicenseError::MissingClaim)?
        .to_owned();
    let license_id = claim_str(claims, "license_id")
        .ok_or(LicenseError::MissingClaim)?
        .to_owned();
    let plan = claim_str(claims, "plan")
        .ok_or(LicenseError::MissingClaim)?
        .to_owned();
    let exp = claim_time(claims, "exp")?;
    let grace_until = match claim_str(claims, "grace_until") {
        Some(_) => claim_time(claims, "grace_until")?,
        None => exp,
    };
    if let Some(not_before) = claim_str(claims, "nbf") {
        let not_before = parse_time(not_before)?;
        if now < not_before {
            return Err(LicenseError::Expired);
        }
    }
    if now > grace_until {
        return Err(LicenseError::Expired);
    }
    let features = match claims.get("features") {
        Some(Value::Array(items)) => {
            let mut set = BTreeSet::new();
            for item in items {
                if let Some(name) = item.as_str()
                    && let Some(feature) = Feature::parse(name)
                {
                    set.insert(feature);
                }
            }
            set
        }
        Some(_) => return Err(LicenseError::Malformed),
        None => features_for_plan(&plan),
    };
    Ok(Verified {
        license_id,
        user_id,
        email,
        org_id: claim_str(claims, "org_id").map(str::to_owned),
        plan,
        features,
        exp,
        grace_until,
        kid: kid.to_owned(),
        token: token.to_owned(),
    })
}

fn features_for_plan(plan: &str) -> BTreeSet<Feature> {
    match plan {
        "pro" | "enterprise" => [
            Feature::Console,
            Feature::Organizations,
            Feature::Invitations,
            Feature::Sso,
        ]
        .into_iter()
        .collect(),
        _ => BTreeSet::new(),
    }
}

fn claim_str<'a>(claims: &'a Value, name: &str) -> Option<&'a str> {
    claims.get(name).and_then(Value::as_str)
}

fn claim_time(claims: &Value, name: &str) -> Result<DateTime<Utc>, LicenseError> {
    parse_time(claim_str(claims, name).ok_or(LicenseError::MissingClaim)?)
}

fn parse_time(raw: &str) -> Result<DateTime<Utc>, LicenseError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| LicenseError::Malformed)
}

fn stamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate_signer;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    fn sample(signer: &Signer, plan: &str) -> String {
        issue(
            signer,
            &IssueInput {
                license_id: "8b1b1b1b-1b1b-4b1b-8b1b-1b1b1b1b1b1b",
                user_id: "11111111-1111-4111-8111-111111111111",
                email: "ada@example.com",
                org_id: Some("22222222-2222-4222-8222-222222222222"),
                plan,
                features: None,
                not_before: at(2026, 1, 1),
                exp: at(2027, 1, 1),
                grace_until: at(2027, 1, 15),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_signed_token_verifies_and_names_the_user() {
        let signer = generate_signer("test-kid").unwrap();
        let token = sample(&signer, "pro");
        let verified = verify(&token, &[signer.trusted_key()], at(2026, 6, 1)).unwrap();
        assert_eq!(verified.email, "ada@example.com");
        assert_eq!(verified.user_id, "11111111-1111-4111-8111-111111111111");
        assert_eq!(verified.plan, "pro");
        assert!(verified.allows(Feature::Console));
        assert!(verified.allows(Feature::Sso));
    }

    #[test]
    fn an_edited_payload_fails_the_signature() {
        let signer = generate_signer("test-kid").unwrap();
        let token = sample(&signer, "pro");
        let mut parts: Vec<String> = token.split('.').map(str::to_owned).collect();
        let mut flipped = parts[2].as_bytes().to_vec();
        let index = flipped.len() / 2;
        flipped[index] = match flipped[index] {
            b'A' => b'B',
            _ => b'A',
        };
        parts[2] = String::from_utf8(flipped).unwrap();
        let edited = parts.join(".");
        let err = verify(&edited, &[signer.trusted_key()], at(2026, 6, 1)).unwrap_err();
        assert_eq!(err, LicenseError::Invalid);
    }

    #[test]
    fn a_token_for_another_purpose_is_rejected() {
        let signer = generate_signer("test-kid").unwrap();
        let mut claims = Claims::new().unwrap();
        claims.issuer("billing").unwrap();
        claims.subject("user").unwrap();
        claims.expiration(&stamp(at(2027, 1, 1))).unwrap();
        claims.add_additional("license_id", "x").unwrap();
        claims.add_additional("email", "a@b.c").unwrap();
        claims.add_additional("plan", "pro").unwrap();
        let mut footer = Footer::new();
        footer.parse_bytes(br#"{"kid":"test-kid"}"#).unwrap();
        let secret = signer.secret_key().unwrap();
        let token = public::sign(&secret, &claims, Some(&footer), None).unwrap();
        let err = verify(&token, &[signer.trusted_key()], at(2026, 6, 1)).unwrap_err();
        assert_eq!(err, LicenseError::WrongPurpose);
    }

    #[test]
    fn a_local_token_is_not_a_license() {
        let signer = generate_signer("test-kid").unwrap();
        let err = verify("v4.local.aaaaaaaa", &[signer.trusted_key()], at(2026, 6, 1)).unwrap_err();
        assert_eq!(err, LicenseError::Malformed);
    }

    #[test]
    fn grace_keeps_a_past_expiry_valid_until_grace_until() {
        let signer = generate_signer("test-kid").unwrap();
        let token = sample(&signer, "enterprise");
        let during = verify(&token, &[signer.trusted_key()], at(2027, 1, 10)).unwrap();
        assert_eq!(during.plan, "enterprise");
        let after = verify(&token, &[signer.trusted_key()], at(2027, 1, 16)).unwrap_err();
        assert_eq!(after, LicenseError::Expired);
    }

    #[test]
    fn an_unknown_kid_is_rejected() {
        let signer = generate_signer("test-kid").unwrap();
        let token = sample(&signer, "pro");
        let other = generate_signer("other").unwrap();
        let err = verify(&token, &[other.trusted_key()], at(2026, 6, 1)).unwrap_err();
        assert_eq!(err, LicenseError::UnknownKey);
    }
}
