//! Where signing keys come from, and the cache in front of them.

use std::time::{Duration, Instant};

use jsonwebtoken::jwk::JwkSet;
use serde::Deserialize;

use crate::error::{OidcError, Result};

/// Where a [`Validator`](crate::Validator) gets the issuer's public keys.
#[derive(Clone)]
pub enum KeySource {
    /// Fetch them from the issuer. The production path.
    Discovery(reqwest::Client),

    /// A fixed set of keys, never fetched over the network. How `charter dev`'s
    /// local issuer runs through the same validation as a real provider.
    Static(Box<JwkSet>),
}

impl std::fmt::Debug for KeySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Discovery(_) => f.write_str("Discovery"),
            Self::Static(_) => f.write_str("Static"),
        }
    }
}

/// The fields Charter reads from a discovery document.
#[derive(Debug, Deserialize)]
struct DiscoveryDocument {
    issuer: String,
    jwks_uri: String,
}

/// A key set plus when it arrived, so we can tell how old it is.
pub(crate) struct CachedJwks {
    pub(crate) jwks: JwkSet,
    pub(crate) fetched_at: Instant,
}

impl CachedJwks {
    pub(crate) fn age(&self) -> Duration {
        self.fetched_at.elapsed()
    }
}

/// Wrap an error behind `context` into [`OidcError::KeysUnavailable`].
fn keys_unavailable(context: &str, err: impl std::fmt::Display) -> OidcError {
    OidcError::KeysUnavailable(format!("{context}: {err}"))
}

/// Fetch the issuer's public keys: read its discovery document, then follow the
/// `jwks_uri` it advertises.
///
/// The document has to name itself as the issuer we configured. Otherwise a
/// redirect, or a mistyped URL, could point us at someone else's keys.
pub(crate) async fn fetch_jwks(http: &reqwest::Client, issuer: &str) -> Result<JwkSet> {
    let discovery_url = format!("{issuer}/.well-known/openid-configuration");

    let document: DiscoveryDocument = http
        .get(&discovery_url)
        .send()
        .await
        .map_err(|err| keys_unavailable("discovery request failed", err))?
        .error_for_status()
        .map_err(|err| keys_unavailable("discovery returned an error", err))?
        .json()
        .await
        .map_err(|err| keys_unavailable("discovery document did not parse", err))?;

    if crate::normalize_issuer(&document.issuer) != issuer {
        return Err(OidcError::IssuerMismatch {
            found: document.issuer,
            expected: issuer.to_owned(),
        });
    }

    http.get(&document.jwks_uri)
        .send()
        .await
        .map_err(|err| keys_unavailable("jwks request failed", err))?
        .error_for_status()
        .map_err(|err| keys_unavailable("jwks returned an error", err))?
        .json()
        .await
        .map_err(|err| keys_unavailable("jwks did not parse", err))
}
