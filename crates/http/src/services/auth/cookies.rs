//! Signed session cookie helpers.
//!
//! Cookies are signed (HMAC) by
//! `axum_extra::extract::cookie::SignedCookieJar` using the cookie key held on
//! [`AuthState`](crate::services::auth::AuthState).

use axum_extra::extract::cookie::{Cookie, SameSite, SignedCookieJar};
use chrono::{DateTime, Utc};

/// Name of the cookie carrying the opaque session token.
pub(crate) const SESSION_COOKIE_NAME: &str = "charter_auth_session_token";

/// Short-lived PASETO access token cookie (optional companion to the session).
pub(crate) const ACCESS_COOKIE_NAME: &str = "charter_access_token";

/// Attach a session cookie to the jar. Always httpOnly, sameSite=Lax. The
/// `secure` flag is left to the caller — set it to `true` in production and
/// `false` in dev/test (`http://localhost`).
pub(crate) fn set_session(
    jar: SignedCookieJar,
    token: String,
    expires_at: DateTime<Utc>,
    secure: bool,
) -> SignedCookieJar {
    let cookie = Cookie::build((SESSION_COOKIE_NAME, token))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .expires(
            time::OffsetDateTime::from_unix_timestamp(expires_at.timestamp())
                .unwrap_or_else(|_| time::OffsetDateTime::now_utc()),
        )
        .build();
    jar.add(cookie)
}

/// Remove the session cookie. Used by `/sign-out`.
pub(crate) fn clear_session(jar: SignedCookieJar, secure: bool) -> SignedCookieJar {
    let cookie = Cookie::build((SESSION_COOKIE_NAME, ""))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .build();
    jar.remove(cookie)
}

/// Read the signed session token from the jar, if present.
pub(crate) fn read_session(jar: &SignedCookieJar) -> Option<String> {
    jar.get(SESSION_COOKIE_NAME).map(|c| c.value().to_owned())
}

/// Attach a short-lived access-token cookie.
pub(crate) fn set_access(
    jar: SignedCookieJar,
    token: String,
    expires_at: DateTime<Utc>,
    secure: bool,
) -> SignedCookieJar {
    let cookie = Cookie::build((ACCESS_COOKIE_NAME, token))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .expires(
            time::OffsetDateTime::from_unix_timestamp(expires_at.timestamp())
                .unwrap_or_else(|_| time::OffsetDateTime::now_utc()),
        )
        .build();
    jar.add(cookie)
}

/// Clear the access-token cookie.
pub(crate) fn clear_access(jar: SignedCookieJar, secure: bool) -> SignedCookieJar {
    let cookie = Cookie::build((ACCESS_COOKIE_NAME, ""))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .build();
    jar.remove(cookie)
}

/// Read the access-token cookie, if present.
pub(crate) fn read_access(jar: &SignedCookieJar) -> Option<String> {
    jar.get(ACCESS_COOKIE_NAME).map(|c| c.value().to_owned())
}
