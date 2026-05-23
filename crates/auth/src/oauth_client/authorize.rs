//! `GET /api/auth/oauth/{provider}/authorize?callbackURL=...`
//!
//! Mints a fresh CSRF token + PKCE verifier, stores both in a short-lived
//! signed state cookie, and 302-redirects the browser to the provider's
//! authorization endpoint with the matching `state` and `code_challenge`
//! query parameters.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::SignedCookieJar;
use serde::Deserialize;

use crate::error::{AuthError, AuthResult};
use crate::state::AuthState;
use crate::tokens;

use super::pkce;
use super::provider::Provider;
use super::state as oauth_state;

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    /// Where to land the user after a successful login. Validated against the
    /// configured trusted-origin allow-list to prevent open redirects (US-022).
    #[serde(default, rename = "callbackURL")]
    pub callback_url: Option<String>,
}

pub async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<AuthorizeQuery>,
) -> AuthResult<Response> {
    let provider = Provider::from_path(&provider_param).ok_or(AuthError::BadRequest("provider"))?;
    let cfg = state
        .config
        .providers
        .get(provider)
        .ok_or(AuthError::BadRequest("provider not configured"))?;

    let redirect_to = resolve_redirect(&state, query.callback_url.as_deref())?;

    let verifier = pkce::random_verifier();
    let challenge = pkce::s256_challenge(&verifier);
    let csrf = tokens::random_session_token();

    let auth_url = build_auth_url(
        &cfg.auth_url,
        &cfg.client_id,
        &state.config.callback_redirect_url(provider),
        &csrf,
        &challenge,
        &cfg.scopes,
    );

    let jar = oauth_state::set_state(
        jar,
        &oauth_state::OAuthStateCookie {
            provider: provider.as_str().to_string(),
            csrf,
            pkce_verifier: verifier,
            redirect_to,
        },
        state.config.cookie_secure,
    );

    Ok((
        StatusCode::FOUND,
        [(header::LOCATION, auth_url)],
        jar,
    )
        .into_response())
}

fn build_auth_url(
    base: &str,
    client_id: &str,
    redirect_uri: &str,
    state_token: &str,
    code_challenge: &str,
    scopes: &[String],
) -> String {
    let mut url = String::from(base);
    url.push(if base.contains('?') { '&' } else { '?' });
    let mut first = true;
    for (k, v) in [
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("state", state_token),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
    ] {
        if !first {
            url.push('&');
        }
        url.push_str(k);
        url.push('=');
        url.push_str(&urlencoding::encode(v));
        first = false;
    }
    if !scopes.is_empty() {
        url.push('&');
        url.push_str("scope=");
        url.push_str(&urlencoding::encode(&scopes.join(" ")));
    }
    url
}

/// US-022: validate the requested `callbackURL` against the configured
/// trusted origins. Without this check an attacker can craft
/// `/oauth/google/authorize?callbackURL=https://evil.example/steal` and the
/// callback handler would 302 the just-authenticated user there.
fn resolve_redirect(state: &AuthState, requested: Option<&str>) -> AuthResult<String> {
    let Some(url) = requested.filter(|s| !s.is_empty()) else {
        return Ok(state.config.base_url.clone());
    };
    if state.config.is_trusted_origin(url) {
        Ok(url.to_string())
    } else {
        Err(AuthError::BadRequest("callbackURL not in trusted origins"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_url_includes_all_required_params() {
        let url = build_auth_url(
            "https://idp.example/auth",
            "client-1",
            "http://localhost/cb",
            "csrf-token",
            "challenge",
            &["openid".into(), "email".into()],
        );
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=client-1"));
        assert!(url.contains("state=csrf-token"));
        assert!(url.contains("code_challenge=challenge"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("scope=openid%20email"));
    }

    #[test]
    fn auth_url_uses_ampersand_when_base_already_has_query() {
        let url = build_auth_url(
            "https://idp.example/auth?foo=bar",
            "c",
            "http://localhost/cb",
            "s",
            "ch",
            &[],
        );
        assert!(url.starts_with("https://idp.example/auth?foo=bar&response_type=code"));
    }
}
