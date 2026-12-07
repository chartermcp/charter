//! Thin HTTP handlers for the `/api/auth/*` surface. No service layer: each
//! handler extracts the request, drives the `database::db::auth::*` repositories on
//! [`AuthState`](crate::services::auth::AuthState) directly, and renders a
//! `kernel::validation::Document` + cookies + status.

pub(crate) mod actor;
pub(crate) mod api_key;
pub(crate) mod change_password;
pub(crate) mod delete_me;
pub(crate) mod exchange;
pub(crate) mod inputs;
pub(crate) mod oauth;
pub(crate) mod principal;
pub(crate) mod refresh;
pub(crate) mod session;
pub(crate) mod sign_in;
pub(crate) mod sign_out;
pub(crate) mod sign_up;
pub(crate) mod token;
pub(crate) mod whoami;

use axum::Router;
use axum::http::HeaderMap;
use axum::routing::{delete, get, post};
use database::db::auth::UserRow;

use crate::state::AppState;

/// Build the auth subrouter. Routes are registered relative to the mount point;
/// the caller nests it under `/api/auth` and finalizes with `.with_state(...)`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/sign-up/email", post(sign_up::handler))
        .route("/sign-in/email", post(sign_in::handler))
        .route("/sign-out", post(sign_out::handler))
        .route("/get-session", get(session::handler))
        .route("/change-password", post(change_password::handler))
        .route("/api-key", post(api_key::create).get(api_key::list))
        .route("/api-key/{id}", delete(api_key::revoke))
        .route("/whoami", get(whoami::handler).patch(whoami::update))
        .route("/me", delete(delete_me::handler))
        .route("/token", post(token::handler))
        .route("/refresh", post(refresh::handler))
        .route("/exchange", post(exchange::handler))
        .route("/oauth/{provider}/authorize", get(oauth::authorize))
        .route("/oauth/{provider}/callback", get(oauth::callback))
}

/// Convert a configured session TTL into a `chrono::Duration`, saturating
/// rather than panicking on the (unreachable) overflow.
pub(crate) fn session_duration(ttl: std::time::Duration) -> chrono::Duration {
    let secs = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
    chrono::Duration::seconds(secs)
}

/// Split a user's comma-separated `role` column into a roles list.
pub(crate) fn roles_of(user: &UserRow) -> Vec<&str> {
    user.role
        .as_deref()
        .map(|s| s.split(',').map(str::trim).filter(|r| !r.is_empty()).collect())
        .unwrap_or_default()
}

/// Client IP used for throttling. When `peer` is a known, trusted proxy,
/// honors `x-forwarded-for` (first hop) / `x-real-ip` from the request;
/// otherwise those headers are attacker-controlled and are ignored in favor
/// of the actual TCP peer address.
pub(crate) fn client_ip(
    headers: &HeaderMap,
    peer: Option<std::net::IpAddr>,
    trusted_proxies: &[std::net::IpAddr],
) -> String {
    let is_trusted_peer = peer.is_some_and(|ip| trusted_proxies.contains(&ip));
    if is_trusted_peer && let Some(ip) = forwarded_header_ip(headers) {
        return ip;
    }
    peer.map_or_else(|| "unknown".to_owned(), |p| p.to_string())
}

/// `x-forwarded-for` (first hop), falling back to `x-real-ip`. Only consulted
/// once the peer is a trusted proxy.
fn forwarded_header_ip(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers.get("x-forwarded-for")
        && let Ok(s) = value.to_str()
        && let Some(first) = s.split(',').next()
    {
        let trimmed = first.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let Some(value) = headers.get("x-real-ip")
        && let Ok(s) = value.to_str()
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use axum::http::HeaderMap;

    use super::client_ip;

    fn headers_with_xff(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", value.parse().unwrap());
        headers
    }

    #[test]
    fn untrusted_peer_ignores_spoofed_xff_and_uses_the_peer_ip() {
        let headers = headers_with_xff("6.6.6.6");
        let peer: IpAddr = "127.0.0.1".parse().unwrap();

        let ip = client_ip(&headers, Some(peer), &[]);

        assert_eq!(ip, "127.0.0.1");
    }

    #[test]
    fn trusted_peer_honors_xff() {
        let headers = headers_with_xff("9.9.9.9, 127.0.0.1");
        let peer: IpAddr = "127.0.0.1".parse().unwrap();

        let ip = client_ip(&headers, Some(peer), &[peer]);

        assert_eq!(ip, "9.9.9.9");
    }

    #[test]
    fn no_peer_and_no_trusted_headers_falls_back_to_unknown() {
        let headers = HeaderMap::new();

        let ip = client_ip(&headers, None, &[]);

        assert_eq!(ip, "unknown");
    }
}
