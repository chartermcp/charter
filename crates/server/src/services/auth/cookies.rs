//! Signed session cookie helpers.
//!
//! The cookie name matches the original Charter Deno deployment
//! (`charter_auth_session_token`) so clients can use the same auth path through
//! `/api/auth/*` without changes. Cookies are signed (HMAC) by
//! `axum_extra::extract::cookie::SignedCookieJar` using the cookie key held on
//! [`AuthState`](crate::services::auth::AuthState).
//!
//! Ported from `crates/api/src/services/auth/cookies.rs`. Only
//! [`read_session`] is used by the bearer/cookie middleware today; the
//! `set`/`clear` writers are retained for the (forthcoming) sign-in surface.
#![allow(dead_code)]

use axum_extra::extract::cookie::{Cookie, SameSite, SignedCookieJar};
use chrono::{DateTime, Utc};

/// Name of the cookie carrying the opaque session token.
pub(crate) const SESSION_COOKIE_NAME: &str = "charter_auth_session_token";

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
