//! Short-lived signed cookie that ferries OAuth state between
//! `/authorize` → browser → `/callback`. Carries the CSRF token, PKCE
//! verifier, and the (validated) post-login redirect target. Bound to one
//! provider so a state minted for Google can't be replayed against GitHub.

use axum_extra::extract::cookie::{Cookie, SameSite, SignedCookieJar};
use serde::{Deserialize, Serialize};

pub(crate) const OAUTH_STATE_COOKIE: &str = "charter_oauth_state";
/// Hard upper bound on how long an authorize → callback dance may take.
/// Matches Better Auth's default.
pub(crate) const STATE_TTL_SECONDS: i64 = 10 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OAuthStateCookie {
    pub provider: String,
    /// Random opaque CSRF token. The provider echoes this back as the
    /// `state` query parameter and we compare for equality.
    pub csrf: String,
    /// PKCE code verifier — never leaves this process and is sent only on
    /// the secure server-to-server token exchange. Browsers see the SHA-256
    /// challenge in the authorize URL.
    pub pkce_verifier: String,
    /// Where to land the user after a successful callback. Must already be
    /// validated against the allow-list by the time it lands here.
    pub redirect_to: String,
}

pub(crate) fn set_state(
    jar: SignedCookieJar,
    state: &OAuthStateCookie,
    secure: bool,
) -> SignedCookieJar {
    // `OAuthStateCookie` is a plain struct of owned `String`s; serialization
    // is total — only errors would be IO, which `to_string` doesn't perform.
    // Fall back to an empty value rather than panicking (the server denies
    // `expect`/`unwrap`); an empty cookie simply fails the CSRF check later.
    let value = serde_json::to_string(state).unwrap_or_default();
    let cookie = Cookie::build((OAUTH_STATE_COOKIE, value))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(time::Duration::seconds(STATE_TTL_SECONDS))
        .build();
    jar.add(cookie)
}

pub(crate) fn read_state(jar: &SignedCookieJar) -> Option<OAuthStateCookie> {
    let raw = jar.get(OAUTH_STATE_COOKIE)?;
    serde_json::from_str(raw.value()).ok()
}

pub(crate) fn clear_state(jar: SignedCookieJar, secure: bool) -> SignedCookieJar {
    let cookie = Cookie::build((OAUTH_STATE_COOKIE, ""))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .build();
    jar.remove(cookie)
}
