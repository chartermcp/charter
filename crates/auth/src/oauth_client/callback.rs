//! `GET /api/auth/oauth/{provider}/callback?code=...&state=...`
//!
//! Completes the authorization-code flow:
//! 1. Read the signed state cookie and assert `state.csrf == query.state`.
//!    Mismatch ⇒ 400 (CSRF defense).
//! 2. Exchange the code for tokens at the provider's `token_url`, presenting
//!    the PKCE verifier from the cookie.
//! 3. Fetch userinfo with the bearer access token.
//! 4. Link / create the local user + account row.
//! 5. Mint a session, set the session cookie, clear the state cookie, and
//!    302 to the original `callbackURL`.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::{CreateAccount, CreateSession, CreateUser};
use serde::Deserialize;
use serde_json::Value;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::cookies;
use crate::error::{AuthError, AuthResult};
use crate::state::AuthState;
use crate::tokens;

use super::profile::OAuthProfile;
use super::provider::{Provider, ProviderConfig};
use super::state as oauth_state;

#[derive(Debug, Deserialize)]
pub(super) struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    /// Some providers return `error` + `error_description` instead of a code
    /// (user denied consent, invalid scope, etc.).
    pub error: Option<String>,
    pub error_description: Option<String>,
}

pub(super) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
    Path(provider_param): Path<String>,
    Query(query): Query<CallbackQuery>,
) -> AuthResult<Response> {
    // -------- 1. parse + provider validation -------------------------------
    let provider = Provider::from_path(&provider_param).ok_or(AuthError::BadRequest("provider"))?;
    let cfg = state
        .config
        .providers
        .get(provider)
        .ok_or(AuthError::BadRequest("provider not configured"))?;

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
        // Always clear the state cookie before bailing so a stale state can't
        // be replayed against a future callback.
        let jar = oauth_state::clear_state(jar, state.config.cookie_secure);
        return Ok((StatusCode::BAD_REQUEST, jar).into_response());
    }

    let code = query
        .code
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or(AuthError::BadRequest("code"))?;
    let state_param = query
        .state
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or(AuthError::BadRequest("state"))?;

    // -------- 2. read + verify state cookie --------------------------------
    let saved =
        oauth_state::read_state(&jar).ok_or(AuthError::BadRequest("missing state cookie"))?;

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
        // Always clear the state on rejection so a tampered state can't be
        // retried.
        let cleared = oauth_state::clear_state(jar, state.config.cookie_secure);
        return Ok((StatusCode::BAD_REQUEST, cleared).into_response());
    }

    // -------- 3. exchange code for tokens ----------------------------------
    let token = exchange_code(
        &state.http,
        cfg,
        code,
        &saved.pkce_verifier,
        &state.config.callback_redirect_url(provider),
    )
    .await?;

    // -------- 4. fetch userinfo --------------------------------------------
    let userinfo = fetch_userinfo(&state.http, cfg, &token.access_token).await?;
    let profile =
        OAuthProfile::parse(provider, &userinfo).map_err(|_| AuthError::InvalidCredentials)?;

    // -------- 5. link / create local user + account ------------------------
    let user_id = upsert_user_and_account(&state, provider, &profile, &token).await?;

    // -------- 6. session + cookies -----------------------------------------
    let session_token = tokens::random_session_token();
    // `session_ttl` is a `u64`-second config value — far below the
    // `chrono::Duration` overflow threshold of i64 milliseconds.
    #[allow(clippy::expect_used)]
    let session_ttl = chrono::Duration::from_std(state.config.session_ttl)
        .expect("session_ttl fits in chrono::Duration");
    let expires_at = Utc::now() + session_ttl;

    state
        .sessions()
        .create(CreateSession {
            user_id,
            token: session_token.clone(),
            expires_at,
            ip_address: None,
            user_agent: None,
        })
        .await?;

    let jar = cookies::set_session(jar, session_token, expires_at, state.config.cookie_secure);
    let jar = oauth_state::clear_state(jar, state.config.cookie_secure);

    Ok((
        StatusCode::FOUND,
        [(header::LOCATION, saved.redirect_to)],
        jar,
    )
        .into_response())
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
) -> AuthResult<TokenResponse> {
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
) -> AuthResult<Value> {
    let response = http
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .header(header::ACCEPT, "application/json")
        // GitHub requires a `User-Agent`. Sending one always is harmless for
        // other providers.
        .header(header::USER_AGENT, "snaapi-auth/0.1")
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
) -> AuthResult<Uuid> {
    let accounts = state.accounts();

    // 1. If we already have an `account` row for (provider, accountId), reuse
    //    its user. This is the steady-state path — every login after the first.
    if let Some(existing) = accounts
        .find_by_provider(provider.as_str(), &profile.account_id)
        .await?
    {
        // Refresh cached tokens so callers get fresh access tokens after each
        // login (matches Better Auth's behavior). We don't fail login on a
        // refresh-cache error — the user is still authenticated — but we
        // emit a warning so stale tokens don't drift silently.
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
    //    otherwise create a fresh user. Account linking by email is safe iff
    //    the provider reports the email as verified — otherwise an attacker
    //    could register a Google account with someone else's email and then
    //    sign in as them by adding a GitHub account with the same address.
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
                role: Some(state.config.default_role.clone()),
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
