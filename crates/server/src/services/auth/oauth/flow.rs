//! OAuth code-flow business logic (`authorize` + `callback`) as [`AuthState`]
//! methods. The handlers stay thin: they read/write the `charter_oauth_state`
//! and session cookies and emit the 302/400, while everything that touches the
//! DB, the provider HTTP endpoints, PKCE, and CSRF lives here.
//!
//! Ported from `crates/api/src/services/auth/oauth/flow.rs`. The only
//! crate-specific changes: the methods hang off `AuthState` (not the api's
//! `AuthService`), errors are the server's [`AuthError`], and the session TTL
//! uses the saturating [`session_duration`](crate::handlers::auth::session_duration)
//! helper rather than the fallible `chrono::Duration::from_std` + `expect`.

use axum::http::header;
use chrono::{DateTime, Utc};
use db::auth::{CreateAccount, CreateSession, CreateUser};
use serde::Deserialize;
use serde_json::Value;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::handlers::auth::session_duration;
use crate::services::auth::AuthState;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;

use super::pkce;
use super::profile::OAuthProfile;
use super::provider::{Provider, ProviderConfig};
use super::state::OAuthStateCookie;

/// What the authorize handler needs: the provider `Location`, the state cookie
/// to set, and whether the cookie must carry the `Secure` attribute.
pub(crate) struct AuthorizeOutcome {
    pub(crate) location: String,
    pub(crate) state_cookie: OAuthStateCookie,
    pub(crate) cookie_secure: bool,
}

/// Outcome of the callback flow. `Redirect` carries the session to set + the
/// post-login destination; `Reject` means the handler should clear the state
/// cookie and return 400.
pub(crate) enum CallbackOutcome {
    Redirect {
        location: String,
        session_token: String,
        expires_at: DateTime<Utc>,
    },
    Reject,
}

#[allow(clippy::multiple_inherent_impl)] // AuthState is intentionally split: the repository bundle lives in `mod.rs`, the OAuth flow here.
impl AuthState {
    pub(crate) fn oauth_authorize(
        &self,
        provider_param: &str,
        callback_url: Option<&str>,
    ) -> Result<AuthorizeOutcome, AuthError> {
        let config = self.config();
        let provider = Provider::from_path(provider_param)
            .ok_or_else(|| AuthError::BadRequest("provider".to_owned()))?;
        let cfg = config
            .providers
            .get(provider)
            .ok_or_else(|| AuthError::BadRequest("provider not configured".to_owned()))?;

        let redirect_to = resolve_redirect(self, callback_url)?;

        let verifier = pkce::random_verifier();
        let challenge = pkce::s256_challenge(&verifier);
        let csrf = tokens::random_session_token();

        let location = build_auth_url(
            &cfg.auth_url,
            &cfg.client_id,
            &config.callback_redirect_url(provider),
            &csrf,
            &challenge,
            &cfg.scopes,
        );

        Ok(AuthorizeOutcome {
            location,
            state_cookie: OAuthStateCookie {
                provider: provider.as_str().to_owned(),
                csrf,
                pkce_verifier: verifier,
                redirect_to,
            },
            cookie_secure: config.cookie_secure,
        })
    }

    /// Complete the authorization-code flow. `saved` is the parsed
    /// `charter_oauth_state` cookie (the handler reads + passes it in).
    pub(crate) async fn oauth_callback(
        &self,
        provider_param: &str,
        query: &CallbackParams,
        saved: Option<OAuthStateCookie>,
    ) -> Result<CallbackOutcome, AuthError> {
        let config = self.config();

        // -------- 1. parse + provider validation ---------------------------
        let provider = Provider::from_path(provider_param)
            .ok_or_else(|| AuthError::BadRequest("provider".to_owned()))?;
        let cfg = config
            .providers
            .get(provider)
            .ok_or_else(|| AuthError::BadRequest("provider not configured".to_owned()))?;

        // Provider-side error path. RFC 6749 §4.1.2.1.
        if let Some(err) = query.error.as_deref() {
            let detail = query
                .error_description
                .as_deref()
                .unwrap_or("provider returned an error");
            tracing::warn!(
                provider = provider.as_str(),
                err,
                detail,
                "oauth provider error"
            );
            return Ok(CallbackOutcome::Reject);
        }

        let code = query
            .code
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AuthError::BadRequest("code".to_owned()))?;
        let state_param = query
            .state
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AuthError::BadRequest("state".to_owned()))?;

        // -------- 2. verify state cookie -----------------------------------
        let Some(saved) = saved else {
            return Err(AuthError::BadRequest("missing state cookie".to_owned()));
        };

        // Constant-time compare so the CSRF check can't be turned into a timing
        // oracle, and provider check bound to *this* state.
        if saved.provider != provider.as_str()
            || saved
                .csrf
                .as_bytes()
                .ct_eq(state_param.as_bytes())
                .unwrap_u8()
                == 0
        {
            tracing::warn!(
                provider = provider.as_str(),
                "oauth state mismatch (CSRF protection)"
            );
            return Ok(CallbackOutcome::Reject);
        }

        // -------- 3. exchange code for tokens ------------------------------
        let token = exchange_code(
            &self.http,
            cfg,
            code,
            &saved.pkce_verifier,
            &config.callback_redirect_url(provider),
        )
        .await?;

        // -------- 4. fetch userinfo ----------------------------------------
        let userinfo = fetch_userinfo(&self.http, cfg, &token.access_token).await?;
        let profile =
            OAuthProfile::parse(provider, &userinfo).map_err(|_| AuthError::InvalidCredentials)?;

        // -------- 5. link / create local user + account --------------------
        let user_id = upsert_user_and_account(self, provider, &profile, &token).await?;

        // -------- 6. session -----------------------------------------------
        let session_token = tokens::random_session_token();
        let expires_at = Utc::now() + session_duration(config.session_ttl);

        self.sessions()
            .create(CreateSession {
                user_id,
                token: session_token.clone(),
                expires_at,
                ip_address: None,
                user_agent: None,
            })
            .await?;

        Ok(CallbackOutcome::Redirect {
            location: saved.redirect_to,
            session_token,
            expires_at,
        })
    }
}

/// Callback query parameters (re-declared here so the DTO lives next to the
/// flow logic that consumes it). The handler parses these via `Query`.
#[derive(Debug, Deserialize)]
pub(crate) struct CallbackParams {
    pub(crate) code: Option<String>,
    pub(crate) state: Option<String>,
    /// Some providers return `error` + `error_description` instead of a code
    /// (user denied consent, invalid scope, etc.).
    pub(crate) error: Option<String>,
    pub(crate) error_description: Option<String>,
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

/// US-022: validate the requested `callbackURL` against the configured trusted
/// origins. Without this check an attacker can craft
/// `/oauth/google/authorize?callbackURL=https://evil.example/steal` and the
/// callback handler would 302 the just-authenticated user there.
fn resolve_redirect(state: &AuthState, requested: Option<&str>) -> Result<String, AuthError> {
    let config = state.config();
    let Some(url) = requested.filter(|s| !s.is_empty()) else {
        return Ok(config.base_url.clone());
    };
    if config.is_trusted_origin(url) {
        Ok(url.to_owned())
    } else {
        Err(AuthError::BadRequest(
            "callbackURL not in trusted origins".to_owned(),
        ))
    }
}

// ---------------------------------------------------------------------------
// Token exchange + userinfo fetch
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
    expires_in: Option<i64>,
    refresh_token_expires_in: Option<i64>,
}

async fn exchange_code(
    http: &reqwest::Client,
    cfg: &ProviderConfig,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<TokenResponse, AuthError> {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", cfg.client_id.as_str()),
        ("client_secret", cfg.client_secret.as_str()),
        ("code_verifier", verifier),
    ];

    let response = http
        .post(&cfg.token_url)
        .header(header::ACCEPT, "application/json")
        .form(&form)
        .send()
        .await
        .map_err(|err| {
            tracing::error!(?err, "oauth token exchange request failed");
            AuthError::InvalidCredentials
        })?;

    if !response.status().is_success() {
        tracing::warn!(
            status = response.status().as_u16(),
            "oauth token exchange rejected"
        );
        return Err(AuthError::InvalidCredentials);
    }

    response.json::<TokenResponse>().await.map_err(|err| {
        tracing::error!(?err, "oauth token exchange response parse failed");
        AuthError::InvalidCredentials
    })
}

async fn fetch_userinfo(
    http: &reqwest::Client,
    cfg: &ProviderConfig,
    access_token: &str,
) -> Result<Value, AuthError> {
    let response = http
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .header(header::ACCEPT, "application/json")
        // GitHub requires a `User-Agent`. Sending one always is harmless for
        // other providers.
        .header(header::USER_AGENT, "charter-auth/0.1")
        .send()
        .await
        .map_err(|err| {
            tracing::error!(?err, "oauth userinfo request failed");
            AuthError::InvalidCredentials
        })?;

    if !response.status().is_success() {
        tracing::warn!(
            status = response.status().as_u16(),
            "oauth userinfo rejected"
        );
        return Err(AuthError::InvalidCredentials);
    }

    response.json::<Value>().await.map_err(|err| {
        tracing::error!(?err, "oauth userinfo response parse failed");
        AuthError::InvalidCredentials
    })
}

// ---------------------------------------------------------------------------
// Account linking
// ---------------------------------------------------------------------------

async fn upsert_user_and_account(
    state: &AuthState,
    provider: Provider,
    profile: &OAuthProfile,
    token: &TokenResponse,
) -> Result<Uuid, AuthError> {
    let accounts = state.accounts();

    // 1. If we already have an `account` row for (provider, accountId), reuse
    //    its user. This is the steady-state path — every login after the first.
    if let Some(existing) = accounts
        .find_by_provider(provider.as_str(), &profile.account_id)
        .await?
    {
        // Refresh cached tokens so callers get fresh access tokens after each
        // login (matches Better Auth's behavior). We don't fail login on a
        // refresh-cache error — the user is still authenticated — but we emit a
        // warning so stale tokens don't drift silently.
        if let Err(err) = accounts
            .update_tokens(
                existing.id,
                Some(token.access_token.as_str()),
                token.refresh_token.as_deref(),
                token.id_token.as_deref(),
                token
                    .expires_in
                    .map(|s| Utc::now() + chrono::Duration::seconds(s)),
                token
                    .refresh_token_expires_in
                    .map(|s| Utc::now() + chrono::Duration::seconds(s)),
            )
            .await
        {
            tracing::warn!(
                ?err,
                account_id = %existing.id,
                provider = provider.as_str(),
                "failed to refresh cached oauth tokens; login proceeding with stale tokens"
            );
        }
        return Ok(existing.user_id);
    }

    // 2. No account yet. If a local user exists with this email, link to it;
    //    otherwise create a fresh user. Account linking by email is safe iff the
    //    provider reports the email as verified — otherwise an attacker could
    //    register a Google account with someone else's email and then sign in as
    //    them by adding a GitHub account with the same address.
    let users = state.users();
    let user_id = if let Some(existing) = users.find_by_email(&profile.email).await? {
        if !profile.email_verified {
            // Email collision against an existing local user, but the provider
            // didn't vouch for the email. Refuse to link silently — surface
            // INVALID_CREDENTIALS rather than auto-merging.
            tracing::warn!(
                email = profile.email,
                provider = provider.as_str(),
                "refused to link unverified oauth email to existing local user"
            );
            return Err(AuthError::InvalidCredentials);
        }
        existing.id
    } else {
        let new = users
            .create(CreateUser {
                name: profile
                    .name
                    .clone()
                    .unwrap_or_else(|| profile.email.clone()),
                email: profile.email.clone(),
                email_verified: Some(profile.email_verified),
                image: profile.image.clone(),
                role: Some(state.config().default_role.clone()),
            })
            .await?;
        new.id
    };

    accounts
        .create(CreateAccount {
            user_id,
            account_id: profile.account_id.clone(),
            provider_id: provider.as_str().to_owned(),
            password: None,
            access_token: Some(token.access_token.clone()),
            refresh_token: token.refresh_token.clone(),
            id_token: token.id_token.clone(),
            access_token_expires_at: token
                .expires_in
                .map(|s| Utc::now() + chrono::Duration::seconds(s)),
            refresh_token_expires_at: token
                .refresh_token_expires_in
                .map(|s| Utc::now() + chrono::Duration::seconds(s)),
            scope: token.scope.clone(),
        })
        .await?;

    Ok(user_id)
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
