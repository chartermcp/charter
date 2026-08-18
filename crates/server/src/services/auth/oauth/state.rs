//! Short-lived encrypted cookie that ferries OAuth state between
//! `/authorize` → browser → `/callback`. Carries the CSRF token, PKCE
//! verifier, and the (validated) post-login redirect target. Bound to one
//! provider so a state minted for Google can't be replayed against GitHub.
//!
//! Encrypted (`PrivateCookieJar`) rather than just signed: the PKCE verifier
//! inside must not be readable by anyone holding the cookie. Session cookies
//! stay on `SignedCookieJar` — only this one changes.

use axum_extra::extract::cookie::{Cookie, PrivateCookieJar, SameSite};
use serde::{Deserialize, Serialize};

pub(crate) const OAUTH_STATE_COOKIE: &str = "charter_oauth_state";
/// Hard upper bound on how long an authorize → callback dance may take.
/// Matches Better Auth's default.
pub(crate) const STATE_TTL_SECONDS: i64 = 10 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OAuthStateCookie {
    pub provider: String,
    /// Random opaque CSRF token, echoed back as the `state` query parameter.
    pub csrf: String,
    /// PKCE code verifier — never leaves this process; only the SHA-256
    /// challenge is sent to the browser.
    pub pkce_verifier: String,
    /// Must already be validated against the allow-list by the time it lands here.
    pub redirect_to: String,
}

pub(crate) fn set_state(
    jar: PrivateCookieJar,
    state: &OAuthStateCookie,
    secure: bool,
) -> PrivateCookieJar {
    // Fall back to empty rather than panicking; an empty cookie simply fails
    // the CSRF check later.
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

pub(crate) fn read_state(jar: &PrivateCookieJar) -> Option<OAuthStateCookie> {
    let raw = jar.get(OAUTH_STATE_COOKIE)?;
    serde_json::from_str(raw.value()).ok()
}

pub(crate) fn clear_state(jar: PrivateCookieJar, secure: bool) -> PrivateCookieJar {
    let cookie = Cookie::build((OAUTH_STATE_COOKIE, ""))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .build();
    jar.remove(cookie)
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse;
    use axum_extra::extract::cookie::Key;

    use super::{
        OAUTH_STATE_COOKIE, OAuthStateCookie, PrivateCookieJar, clear_state, read_state, set_state,
    };

    fn test_key() -> Key {
        Key::from(&[7u8; 64])
    }

    fn sample_state() -> OAuthStateCookie {
        OAuthStateCookie {
            provider: "google".to_owned(),
            csrf: "csrf-token".to_owned(),
            pkce_verifier: "super-secret-verifier".to_owned(),
            redirect_to: "http://localhost:3000".to_owned(),
        }
    }

    /// Pull the raw `Set-Cookie` header value off a jar response, the
    /// wire-format bytes an attacker sniffing the cookie would actually see.
    fn set_cookie_header(jar: PrivateCookieJar) -> String {
        let response = jar.into_response();
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .expect("state cookie set")
            .to_str()
            .expect("ascii header")
            .to_owned()
    }

    #[test]
    fn round_trips_through_set_and_read() {
        let jar = set_state(PrivateCookieJar::new(test_key()), &sample_state(), false);
        let read = read_state(&jar).expect("state cookie round-trips");
        assert_eq!(read.pkce_verifier, "super-secret-verifier");
        assert_eq!(read.provider, "google");
    }

    #[test]
    fn wire_value_does_not_contain_the_pkce_verifier_in_plaintext() {
        let jar = set_state(PrivateCookieJar::new(test_key()), &sample_state(), false);
        let raw = set_cookie_header(jar);

        assert!(!raw.contains("super-secret-verifier"));
        assert!(!raw.contains("google"));
        assert!(!raw.contains("csrf-token"));
    }

    #[test]
    fn clear_state_empties_the_cookie() {
        // A removal `Set-Cookie` is only emitted for a cookie the jar saw as
        // incoming (`original`) — the same shape a real callback request
        // arrives in, having received the cookie from a prior `/authorize`.
        let issued = set_cookie_header(set_state(
            PrivateCookieJar::new(test_key()),
            &sample_state(),
            false,
        ));
        let issued_value = issued
            .split(';')
            .next()
            .and_then(|kv| kv.split_once('='))
            .map(|(_, v)| v)
            .unwrap_or_default();

        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            format!("{OAUTH_STATE_COOKIE}={issued_value}")
                .parse()
                .unwrap(),
        );
        let jar = PrivateCookieJar::from_headers(&headers, test_key());

        let raw = set_cookie_header(clear_state(jar, false));

        let value = raw
            .split(';')
            .next()
            .and_then(|kv| kv.split_once('='))
            .map(|(_, v)| v)
            .unwrap_or_default();
        assert!(
            value.is_empty(),
            "cleared cookie must carry no value, got {raw}"
        );
        assert!(raw.starts_with(OAUTH_STATE_COOKIE));
    }
}
