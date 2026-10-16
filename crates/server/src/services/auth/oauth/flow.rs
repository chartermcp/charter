//! OAuth code-flow business logic (`authorize` + `callback`) as [`AuthState`]
//! methods. Handlers stay thin (cookies + 302/400); DB access, provider HTTP
//! calls, PKCE, and CSRF live here.

use axum::http::header;
use chrono::{DateTime, Utc};
use kernel::db::auth::{CreateAccount, CreateSession, CreateUser};
use serde::Deserialize;
use serde_json::Value;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::handlers::auth::session_duration;
use crate::services::auth::AuthConfig;
use crate::services::auth::AuthState;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;

use super::pkce;
use super::profile::OAuthProfile;
use super::provider::{OAuthProviders, Provider, ProviderConfig};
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
        access_token: String,
        access_expires_at: DateTime<Utc>,
    },
    Reject,
}

#[expect(clippy::multiple_inherent_impl)] // AuthState is intentionally split: the repository bundle lives in `mod.rs`, the OAuth flow here.
impl AuthState {
    pub(crate) fn oauth_authorize(
        &self,
        provider_param: &str,
        callback_url: Option<&str>,
    ) -> Result<AuthorizeOutcome, AuthError> {
        let config = self.config();
        let (provider, cfg) = resolve_provider(provider_param, &config.providers)?;

        let redirect_to = resolve_redirect(config, callback_url)?;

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

        let (provider, cfg, code, saved) =
            match precheck_callback(provider_param, query, saved, &config.providers)? {
                PrecheckOutcome::Proceed {
                    provider,
                    cfg,
                    code,
                    saved,
                } => (provider, cfg, code, saved),
                PrecheckOutcome::Reject => return Ok(CallbackOutcome::Reject),
            };

        let token = exchange_code(
            &self.http,
            cfg,
            code,
            &saved.pkce_verifier,
            &config.callback_redirect_url(provider),
        )
        .await?;

        let userinfo = fetch_userinfo(&self.http, cfg, &token.access_token).await?;
        let profile = OAuthProfile::parse(provider, &userinfo).map_err(|err| {
            tracing::error!(?err, "oauth profile parse failed");
            AuthError::InvalidCredentials
        })?;

        let user_id = upsert_user_and_account(self, provider, &profile, &token).await?;

        let session_token = tokens::random_session_token();
        let expires_at = Utc::now() + session_duration(config.session_ttl);

        let session = self
            .sessions()
            .create(CreateSession {
                user_id,
                token: session_token.clone(),
                expires_at,
                ip_address: None,
                user_agent: None,
            })
            .await?;

        let user = self
            .users()
            .get(user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        let (access_token, access_expires_at) =
            crate::services::auth::access_token::mint_session_access(self, &user, &session)?;

        Ok(CallbackOutcome::Redirect {
            location: saved.redirect_to,
            session_token,
            expires_at,
            access_token,
            access_expires_at,
        })
    }
}

/// Callback query parameters, parsed by the handler via `Query`.
#[derive(Debug, Deserialize)]
pub(crate) struct CallbackParams {
    pub(crate) code: Option<String>,
    pub(crate) state: Option<String>,
    /// Providers return `error` + `error_description` instead of a code when
    /// the user denies consent or scope is invalid.
    pub(crate) error: Option<String>,
    pub(crate) error_description: Option<String>,
}

/// Result of [`precheck_callback`]: proceed to token exchange, or a "soft"
/// rejection (provider `error=`, CSRF mismatch) treated as
/// [`CallbackOutcome::Reject`] without an [`AuthError`].
enum PrecheckOutcome<'a> {
    Proceed {
        provider: Provider,
        cfg: &'a ProviderConfig,
        code: &'a str,
        saved: OAuthStateCookie,
    },
    Reject,
}

/// Resolve `provider_param` (the raw `{provider}` path segment) to a known
/// [`Provider`] with a configured [`ProviderConfig`]. Shared by
/// `oauth_authorize` and `precheck_callback` so the validation rules and
/// [`AuthError::BadRequest`] messages can't drift between them.
fn resolve_provider<'a>(
    provider_param: &str,
    providers: &'a OAuthProviders,
) -> Result<(Provider, &'a ProviderConfig), AuthError> {
    let provider = Provider::from_path(provider_param)
        .ok_or_else(|| AuthError::BadRequest("provider".to_owned()))?;
    let cfg = providers
        .get(provider)
        .ok_or_else(|| AuthError::BadRequest("provider not configured".to_owned()))?;
    Ok((provider, cfg))
}

/// Pure, pre-network half of [`AuthState::oauth_callback`]: provider lookup,
/// provider `error=` passthrough, missing `code`/`state`/state-cookie, and
/// the constant-time CSRF/provider-binding check.
fn precheck_callback<'a>(
    provider_param: &str,
    query: &'a CallbackParams,
    saved: Option<OAuthStateCookie>,
    providers: &'a OAuthProviders,
) -> Result<PrecheckOutcome<'a>, AuthError> {
    let (provider, cfg) = resolve_provider(provider_param, providers)?;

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
        return Ok(PrecheckOutcome::Reject);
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

    let Some(saved) = saved else {
        return Err(AuthError::BadRequest("missing state cookie".to_owned()));
    };

    // Constant-time compare so a mismatch can't be timed to guess the value;
    // also confirms the state was issued for this provider.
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
        return Ok(PrecheckOutcome::Reject);
    }

    Ok(PrecheckOutcome::Proceed {
        provider,
        cfg,
        code,
        saved,
    })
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
        url.push_str(&encode_query_component(v));
        first = false;
    }
    if !scopes.is_empty() {
        url.push('&');
        url.push_str("scope=");
        url.push_str(&encode_query_component(&scopes.join(" ")));
    }
    url
}

/// Percent-encode a query value. Space is `%20`, not `+`, so a scope list
/// stays in the form identity providers already accept.
fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if is_unreserved(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0f));
        }
    }
    out
}

const fn is_unreserved(byte: u8) -> bool {
    matches!(
        byte,
        b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'.' | b'_' | b'~'
    )
}

fn hex_digit(nibble: u8) -> char {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'A', 'B', 'C', 'D', 'E', 'F',
    ];
    HEX[usize::from(nibble)]
}

/// US-022: validate the requested `callbackURL` against the configured trusted
/// origins. Without this check an attacker can craft
/// `/oauth/google/authorize?callbackURL=https://evil.example/steal` and the
/// callback handler would 302 the just-authenticated user there.
fn resolve_redirect(config: &AuthConfig, requested: Option<&str>) -> Result<String, AuthError> {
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
        // GitHub requires a User-Agent; harmless for other providers.
        .header(
            header::USER_AGENT,
            concat!("charter/", env!("CARGO_PKG_VERSION")),
        )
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

async fn upsert_user_and_account(
    state: &AuthState,
    provider: Provider,
    profile: &OAuthProfile,
    token: &TokenResponse,
) -> Result<Uuid, AuthError> {
    let accounts = state.accounts();

    // Common case: an `account` row for (provider, accountId) already
    // exists, so reuse its user.
    if let Some(existing) = accounts
        .find_by_provider(provider.as_str(), &profile.account_id)
        .await?
    {
        // Refresh cached tokens; don't fail login on a refresh-cache error
        // (the user is still authenticated) but warn so drift is visible.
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

    // No account yet — but that check and the insert below are separate
    // round-trips, so a concurrent callback for the same identity can win
    // the race in between. Advisory only: `accounts.create` resolves the
    // real race in Postgres via `uq_accounts_provider_account`, and this
    // function returns whichever `user_id` it reports back, so both racing
    // callers end up agreeing on the same account.
    //
    // Link to an existing local user by email only if the provider verified
    // it — otherwise an attacker could register a Google account with
    // someone else's email and sign in as them via GitHub.
    let users = state.users();
    let user_id = if let Some(existing) = users.find_by_email(&profile.email).await? {
        link_to_local_user(existing.id, profile, provider)?
    } else {
        match users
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
            .await
        {
            Ok(new) => new.id,
            // A concurrent callback for the same address created the user
            // between the lookup above and here. Adopt that row rather than
            // failing the login, but through the same verified-email gate the
            // non-racing path uses.
            Err(kernel::db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("metadata_idx_users_email") =>
            {
                let existing = users
                    .find_by_email(&profile.email)
                    .await?
                    .ok_or(AuthError::InvalidCredentials)?;
                link_to_local_user(existing.id, profile, provider)?
            }
            Err(err) => return Err(AuthError::from(err)),
        }
    };

    // `create` returns the winning row even on a lost race, which may belong
    // to a `user_id` other than the one resolved above — use it, not the
    // local variable, so both racing callers log in as the same user.
    let account = accounts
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

    Ok(account.user_id)
}

/// Reuse of an existing local account by matching email, allowed only when the
/// provider vouches the address is verified — otherwise registering a provider
/// account with someone else's email would be enough to sign in as them.
fn link_to_local_user(
    user_id: Uuid,
    profile: &OAuthProfile,
    provider: Provider,
) -> Result<Uuid, AuthError> {
    if profile.email_verified {
        Ok(user_id)
    } else {
        tracing::warn!(
            email = profile.email,
            provider = provider.as_str(),
            "refused to link unverified oauth email to existing local user"
        );
        Err(AuthError::InvalidCredentials)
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

    #[test]
    fn query_component_leaves_unreserved_characters() {
        assert_eq!(encode_query_component("abcXYZ09-._~"), "abcXYZ09-._~");
    }

    #[test]
    fn query_component_percent_encodes_space_and_reserved() {
        assert_eq!(encode_query_component("a b"), "a%20b");
        assert_eq!(encode_query_component("a&b=c?d/e"), "a%26b%3Dc%3Fd%2Fe");
    }

    #[test]
    fn query_component_percent_encodes_non_ascii_as_utf8() {
        assert_eq!(encode_query_component("café"), "caf%C3%A9");
    }

    fn google_providers() -> OAuthProviders {
        OAuthProviders {
            google: Some(ProviderConfig {
                client_id: "client".into(),
                client_secret: "secret".into(),
                auth_url: "https://idp.example/auth".into(),
                token_url: "https://idp.example/token".into(),
                userinfo_url: "https://idp.example/userinfo".into(),
                scopes: vec!["openid".into()],
            }),
            github: None,
        }
    }

    #[test]
    fn resolve_provider_rejects_unknown_provider() {
        let providers = google_providers();

        let err = resolve_provider("myspace", &providers).expect_err("myspace is not a Provider");
        assert!(matches!(err, AuthError::BadRequest(ref m) if m == "provider"));
    }

    #[test]
    fn resolve_provider_rejects_known_but_unconfigured_provider() {
        let providers = google_providers();

        let err = resolve_provider("github", &providers).expect_err("github has no ProviderConfig");
        assert!(matches!(err, AuthError::BadRequest(ref m) if m == "provider not configured"));
    }

    fn params(code: Option<&str>, state: Option<&str>) -> CallbackParams {
        CallbackParams {
            code: code.map(str::to_owned),
            state: state.map(str::to_owned),
            error: None,
            error_description: None,
        }
    }

    fn saved_state(provider: &str, csrf: &str) -> OAuthStateCookie {
        OAuthStateCookie {
            provider: provider.to_owned(),
            csrf: csrf.to_owned(),
            pkce_verifier: "verifier".into(),
            redirect_to: "http://localhost:3000".into(),
        }
    }

    /// Unwraps `Err(AuthError::BadRequest(_))`, panicking otherwise, so tests
    /// can assert on the exact message.
    fn bad_request_message(result: Result<PrecheckOutcome<'_>, AuthError>) -> String {
        match result {
            Err(AuthError::BadRequest(m)) => m,
            other => panic!("expected Err(BadRequest(_)), got {other:?}"),
        }
    }

    impl std::fmt::Debug for PrecheckOutcome<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Proceed { provider, .. } => {
                    write!(f, "Proceed {{ provider: {provider:?}, .. }}")
                }
                Self::Reject => write!(f, "Reject"),
            }
        }
    }

    #[test]
    fn precheck_rejects_unknown_provider() {
        let providers = google_providers();
        let query = params(Some("code"), Some("state"));

        let msg = bad_request_message(precheck_callback("myspace", &query, None, &providers));
        assert_eq!(msg, "provider");
    }

    #[test]
    fn precheck_rejects_known_but_unconfigured_provider() {
        let providers = google_providers();
        let query = params(Some("code"), Some("state"));

        let msg = bad_request_message(precheck_callback("github", &query, None, &providers));
        assert_eq!(msg, "provider not configured");
    }

    #[test]
    fn precheck_rejects_missing_code() {
        let providers = google_providers();
        let query = params(None, Some("state"));
        let saved = saved_state("google", "state");

        let msg = bad_request_message(precheck_callback("google", &query, Some(saved), &providers));
        assert_eq!(msg, "code");
    }

    #[test]
    fn precheck_rejects_missing_state() {
        let providers = google_providers();
        let query = params(Some("code"), None);
        let saved = saved_state("google", "csrf");

        let msg = bad_request_message(precheck_callback("google", &query, Some(saved), &providers));
        assert_eq!(msg, "state");
    }

    #[test]
    fn precheck_rejects_missing_state_cookie() {
        let providers = google_providers();
        let query = params(Some("code"), Some("state"));

        let msg = bad_request_message(precheck_callback("google", &query, None, &providers));
        assert_eq!(msg, "missing state cookie");
    }

    #[test]
    fn precheck_rejects_csrf_state_mismatch() {
        let providers = google_providers();
        let query = params(Some("code"), Some("tampered-state"));
        // Same provider, different CSRF token.
        let saved = saved_state("google", "actual-csrf");

        let outcome = precheck_callback("google", &query, Some(saved), &providers)
            .expect("soft rejection is Ok(Reject), not Err");
        assert!(matches!(outcome, PrecheckOutcome::Reject));
    }

    #[test]
    fn precheck_rejects_state_minted_for_a_different_provider() {
        let providers = google_providers();
        let query = params(Some("code"), Some("csrf"));
        // provider=github cookie, replayed against the google callback.
        let saved = saved_state("github", "csrf");

        let outcome = precheck_callback("google", &query, Some(saved), &providers)
            .expect("soft rejection is Ok(Reject), not Err");
        assert!(matches!(outcome, PrecheckOutcome::Reject));
    }

    #[test]
    fn precheck_rejects_provider_error_response() {
        let providers = google_providers();
        let mut query = params(Some("code"), Some("csrf"));
        query.error = Some("access_denied".into());

        // Error passthrough happens before code/state/cookie checks, so this
        // must reject even though `saved` is `None`.
        let outcome = precheck_callback("google", &query, None, &providers)
            .expect("soft rejection is Ok(Reject), not Err");
        assert!(matches!(outcome, PrecheckOutcome::Reject));
    }

    fn test_auth_config(trusted: Vec<&str>) -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            token_signing_key: [0; 32],
            session_ttl: std::time::Duration::from_secs(60),
            access_token_ttl: std::time::Duration::from_secs(900),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: "http://localhost:3000".into(),
            trusted_origins: trusted.into_iter().map(String::from).collect(),
            password_policy: crate::services::auth::credentials::PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    #[test]
    fn resolve_redirect_accepts_a_trusted_callback_url() {
        let config = test_auth_config(vec!["https://app.example.com"]);

        let redirect = resolve_redirect(&config, Some("https://app.example.com/welcome"))
            .expect("trusted origin must resolve");
        assert_eq!(redirect, "https://app.example.com/welcome");
    }

    #[test]
    fn resolve_redirect_rejects_an_untrusted_callback_url() {
        let config = test_auth_config(vec![]);

        let err = resolve_redirect(&config, Some("https://evil.example/steal"))
            .expect_err("untrusted origin must be rejected");
        assert!(matches!(err, AuthError::BadRequest(_)));
    }

    /// `Database` stub that panics if invoked: `oauth_authorize`'s
    /// provider-validation failure must return before any DB access.
    struct UnreachableDb;

    #[async_trait::async_trait]
    impl kernel::db::Database for UnreachableDb {
        fn dialect(&self) -> kernel::db::Dialect {
            kernel::db::Dialect::Postgres
        }

        async fn ping(&self) -> kernel::db::DatabaseResult<()> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn insert(
            &self,
            _table: &str,
            _data: &Value,
        ) -> kernel::db::DatabaseResult<kernel::db::Record> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn get(
            &self,
            _table: &str,
            _id: Uuid,
            _scope: &[kernel::db::DbFilter],
        ) -> kernel::db::DatabaseResult<Option<kernel::db::Record>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn list(
            &self,
            _table: &str,
            _query: &kernel::db::DbListQuery,
        ) -> kernel::db::DatabaseResult<Vec<kernel::db::Record>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn list_by_ids(
            &self,
            _table: &str,
            _ids: &[Uuid],
            _scope: &[kernel::db::DbFilter],
        ) -> kernel::db::DatabaseResult<Vec<kernel::db::Record>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn count(
            &self,
            _table: &str,
            _filter: Option<&kernel::db::DbListQuery>,
        ) -> kernel::db::DatabaseResult<i64> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn update(
            &self,
            _table: &str,
            _id: Uuid,
            _data: &Value,
            _scope: &[kernel::db::DbFilter],
        ) -> kernel::db::DatabaseResult<Option<kernel::db::Record>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn delete(
            &self,
            _table: &str,
            _id: Uuid,
            _scope: &[kernel::db::DbFilter],
        ) -> kernel::db::DatabaseResult<bool> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn scope_admits(
            &self,
            _candidate: &Value,
            _scope: &[kernel::db::DbFilter],
        ) -> kernel::db::DatabaseResult<bool> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn execute(
            &self,
            _sql: &str,
            _params: &[Value],
        ) -> kernel::db::DatabaseResult<Vec<Value>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }

        async fn begin(&self) -> kernel::db::DatabaseResult<Box<dyn kernel::db::Transaction>> {
            unreachable!("oauth_authorize must reject before touching the DB")
        }
    }

    /// `AuthState` with only `google` configured, backed by `UnreachableDb`.
    fn test_auth_state_with_google() -> AuthState {
        let mut config = test_auth_config(vec![]);
        config.providers = google_providers();
        AuthState::new(std::sync::Arc::new(UnreachableDb), config)
    }

    #[test]
    fn oauth_authorize_rejects_unknown_provider() {
        let state = test_auth_state_with_google();

        let Err(err) = state.oauth_authorize("myspace", None) else {
            panic!("myspace is not a Provider, expected Err");
        };
        assert!(matches!(err, AuthError::BadRequest(ref m) if m == "provider"));
    }

    #[test]
    fn oauth_authorize_rejects_known_but_unconfigured_provider() {
        let state = test_auth_state_with_google();

        let Err(err) = state.oauth_authorize("github", None) else {
            panic!("github has no ProviderConfig, expected Err");
        };
        assert!(matches!(err, AuthError::BadRequest(ref m) if m == "provider not configured"));
    }
}
