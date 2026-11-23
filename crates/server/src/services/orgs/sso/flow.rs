//! Org OIDC authorize/callback business logic. Handlers keep cookies and
//! redirects; provider discovery, token exchange, account linking, and session
//! creation live here.

use std::net::SocketAddr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use kernel::db::auth::{Accounts, CreateAccount, CreateSession, CreateUser, Users};
use kernel::db::{CreateMember, Members, OrgRole, SsoProviderRow, SsoProviders};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::handlers::auth::session_duration;
use crate::jobs::ssrf;
use crate::services::auth::config::AuthConfig;
use crate::services::auth::oauth::pkce;
use crate::services::auth::oauth::state::OAuthStateCookie;
use crate::services::auth::tokens;
use crate::state::AppState;

#[derive(Debug)]
pub(crate) enum SsoFlowError {
    BadRequest(String),
    Database(kernel::db::Error),
    Internal(String),
}

impl From<kernel::db::Error> for SsoFlowError {
    fn from(err: kernel::db::Error) -> Self {
        Self::Database(err)
    }
}

/// Query parameters for `GET /api/orgs/sso/authorize`.
#[derive(Debug, Deserialize)]
pub(crate) struct AuthorizeQuery {
    pub(crate) domain: Option<String>,
    pub(crate) org_id: Option<Uuid>,
    #[serde(rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

/// Callback query parameters, parsed by the handler via `Query`.
#[derive(Debug, Deserialize)]
pub(crate) struct CallbackQuery {
    pub(crate) code: Option<String>,
    pub(crate) state: Option<String>,
    pub(crate) error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OidcDiscovery {
    #[serde(rename = "authorization_endpoint")]
    authorization: String,
    #[serde(rename = "token_endpoint")]
    token: String,
    #[serde(rename = "userinfo_endpoint")]
    userinfo: String,
}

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

pub(crate) async fn authorize(
    state: &AppState,
    query: &AuthorizeQuery,
) -> Result<AuthorizeOutcome, SsoFlowError> {
    let provider = resolve_provider(state, query).await?;
    let redirect_to = resolve_redirect(state.auth().config(), query.callback_url.as_deref())
        .map_err(SsoFlowError::BadRequest)?;
    let discovery = fetch_discovery(&provider.issuer)
        .await
        .map_err(|err| SsoFlowError::BadRequest(format!("oidc discovery failed: {err}")))?;
    let verifier = pkce::random_verifier();
    let challenge = pkce::s256_challenge(&verifier);
    let csrf = tokens::random_session_token();
    let redirect_uri = format!(
        "{}/api/orgs/sso/callback",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let Ok(mut location) = url::Url::parse(&discovery.authorization) else {
        return Err(SsoFlowError::BadRequest(
            "invalid authorization_endpoint".to_owned(),
        ));
    };
    {
        let mut q = location.query_pairs_mut();
        q.append_pair("response_type", "code");
        q.append_pair("client_id", &provider.client_id);
        q.append_pair("redirect_uri", &redirect_uri);
        q.append_pair("scope", "openid email profile");
        q.append_pair("state", &csrf);
        q.append_pair("code_challenge", &challenge);
        q.append_pair("code_challenge_method", "S256");
    }
    Ok(AuthorizeOutcome {
        location: location.to_string(),
        state_cookie: OAuthStateCookie {
            provider: format!("oidc:{}", provider.org_id),
            csrf,
            pkce_verifier: verifier,
            redirect_to,
        },
        cookie_secure: state.auth().config().cookie_secure,
    })
}

#[expect(clippy::too_many_lines)]
pub(crate) async fn callback(
    state: &AppState,
    query: &CallbackQuery,
    saved: Option<OAuthStateCookie>,
) -> Result<CallbackOutcome, SsoFlowError> {
    if query.error.is_some() {
        return Ok(CallbackOutcome::Reject);
    }
    let (Some(code), Some(csrf)) = (query.code.as_deref(), query.state.as_deref()) else {
        return Ok(CallbackOutcome::Reject);
    };
    let Some(cookie) = saved else {
        return Err(SsoFlowError::BadRequest(
            "missing oauth state cookie".to_owned(),
        ));
    };
    if cookie.csrf != csrf {
        return Ok(CallbackOutcome::Reject);
    }
    let Some(org_id) = cookie
        .provider
        .strip_prefix("oidc:")
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        return Ok(CallbackOutcome::Reject);
    };
    let provider = match SsoProviders::new(state.db()).get_for_org(org_id).await {
        Ok(Some(p)) if p.enabled => p,
        Ok(_) => {
            return Err(SsoFlowError::BadRequest(
                "sso is not enabled for this organization".to_owned(),
            ));
        }
        Err(err) => return Err(SsoFlowError::from(err)),
    };
    let discovery = fetch_discovery(&provider.issuer)
        .await
        .map_err(|err| SsoFlowError::BadRequest(format!("oidc discovery failed: {err}")))?;
    let redirect_uri = format!(
        "{}/api/orgs/sso/callback",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let token_json = exchange_code(
        &discovery.token,
        &provider.client_id,
        &provider.client_secret,
        code,
        &redirect_uri,
        &cookie.pkce_verifier,
    )
    .await
    .map_err(|err| SsoFlowError::BadRequest(format!("token exchange failed: {err}")))?;
    let access_token = token_json
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if access_token.is_empty() {
        return Err(SsoFlowError::BadRequest(
            "token response missing access_token".to_owned(),
        ));
    }
    let profile = fetch_userinfo(&discovery.userinfo, access_token)
        .await
        .map_err(|err| SsoFlowError::BadRequest(format!("userinfo failed: {err}")))?;
    let email = profile
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if email.is_empty() {
        return Err(SsoFlowError::BadRequest(
            "userinfo missing email".to_owned(),
        ));
    }
    let email_verified = profile
        .get("email_verified")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !email_verified {
        return Err(SsoFlowError::BadRequest(
            "identity provider did not verify the email address".to_owned(),
        ));
    }
    if !email_domain_allowed(&email, &provider.domains) {
        return Err(SsoFlowError::BadRequest(
            "email domain is not allowed for this sso provider".to_owned(),
        ));
    }
    let name = profile.get("name").and_then(Value::as_str).map_or_else(
        || email.split('@').next().unwrap_or("user").to_owned(),
        str::to_owned,
    );
    let subject = profile
        .get("sub")
        .and_then(Value::as_str)
        .unwrap_or(&email)
        .to_owned();

    let users = Users::new(state.db());
    let accounts = Accounts::new(state.db());
    let provider_id = format!("oidc:{org_id}");
    let user = match accounts.find_by_provider(&provider_id, &subject).await {
        Ok(Some(account)) => match users.get(account.user_id).await {
            Ok(Some(u)) => u,
            Ok(None) => {
                return Err(SsoFlowError::Internal(
                    "sso account user missing".to_owned(),
                ));
            }
            Err(err) => return Err(SsoFlowError::from(err)),
        },
        Ok(None) => {
            let user = match users.find_by_email(&email).await {
                Ok(Some(existing)) => {
                    if existing.is_admin() {
                        return Err(SsoFlowError::BadRequest(
                            "cannot link sso to an operator account".to_owned(),
                        ));
                    }
                    existing
                }
                Ok(None) => match users
                    .create(CreateUser {
                        name: name.clone(),
                        email: email.clone(),
                        email_verified: Some(true),
                        image: None,
                        role: Some(state.auth().config().default_role.clone()),
                    })
                    .await
                {
                    Ok(u) => u,
                    Err(err) => return Err(SsoFlowError::from(err)),
                },
                Err(err) => return Err(SsoFlowError::from(err)),
            };
            if let Err(err) = accounts
                .create(CreateAccount {
                    user_id: user.id,
                    account_id: subject,
                    provider_id: provider_id.clone(),
                    password: None,
                    access_token: None,
                    refresh_token: None,
                    id_token: None,
                    access_token_expires_at: None,
                    refresh_token_expires_at: None,
                    scope: None,
                })
                .await
            {
                return Err(SsoFlowError::from(err));
            }
            user
        }
        Err(err) => return Err(SsoFlowError::from(err)),
    };

    if Members::new(state.db())
        .get(org_id, user.id)
        .await
        .ok()
        .flatten()
        .is_none()
        && let Err(err) = Members::new(state.db())
            .create(CreateMember {
                org_id,
                user_id: user.id,
                org_role: OrgRole::Member,
            })
            .await
    {
        return Err(SsoFlowError::from(err));
    }

    let session_token = tokens::random_session_token();
    let expires_at = Utc::now() + session_duration(state.auth().config().session_ttl);
    if let Err(err) = state
        .auth()
        .sessions()
        .create(CreateSession {
            user_id: user.id,
            token: session_token.clone(),
            expires_at,
            ip_address: None,
            user_agent: None,
        })
        .await
    {
        return Err(SsoFlowError::from(err));
    }

    let redirect_to = resolve_redirect(state.auth().config(), Some(&cookie.redirect_to))
        .map_err(SsoFlowError::BadRequest)?;

    Ok(CallbackOutcome::Redirect {
        location: redirect_to,
        session_token,
        expires_at,
    })
}

async fn resolve_provider(
    state: &AppState,
    query: &AuthorizeQuery,
) -> Result<SsoProviderRow, SsoFlowError> {
    if let Some(org_id) = query.org_id {
        return match SsoProviders::new(state.db()).get_for_org(org_id).await {
            Ok(Some(p)) if p.enabled => Ok(p),
            Ok(_) => Err(SsoFlowError::BadRequest(
                "sso is not enabled for this organization".to_owned(),
            )),
            Err(err) => Err(SsoFlowError::from(err)),
        };
    }
    let domain = query
        .domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SsoFlowError::BadRequest("domain or org_id is required".to_owned()))?;
    match SsoProviders::new(state.db())
        .find_by_email_domain(domain)
        .await
    {
        Ok(Some(p)) => Ok(p),
        Ok(None) => Err(SsoFlowError::BadRequest(
            "no sso provider for that domain".to_owned(),
        )),
        Err(err) => Err(SsoFlowError::from(err)),
    }
}

/// Same trusted-origin rule as social OAuth, plus same-site relative paths
/// (`/console`) so the console default works without an absolute URL.
pub(crate) fn resolve_redirect(
    config: &AuthConfig,
    requested: Option<&str>,
) -> Result<String, String> {
    let Some(url) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok("/console".to_owned());
    };
    if is_safe_relative_path(url) {
        return Ok(url.to_owned());
    }
    if config.is_trusted_origin(url) {
        Ok(url.to_owned())
    } else {
        Err("callbackURL not in trusted origins".to_owned())
    }
}

fn is_safe_relative_path(url: &str) -> bool {
    url.starts_with('/') && !url.starts_with("//") && !url.contains('\\')
}

fn email_domain_allowed(email: &str, domains: &[String]) -> bool {
    let Some((_, domain)) = email.rsplit_once('@') else {
        return false;
    };
    let domain = domain.trim().to_ascii_lowercase();
    !domain.is_empty()
        && domains
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&domain))
}

async fn fetch_discovery(issuer: &str) -> Result<OidcDiscovery, String> {
    let url = format!(
        "{}/.well-known/openid-configuration",
        issuer.trim_end_matches('/')
    );
    let client = public_client(&url).await?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    resp.json::<OidcDiscovery>()
        .await
        .map_err(|e| e.to_string())
}

async fn exchange_code(
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<Value, String> {
    let client = public_client(token_url).await?;
    let resp = client
        .post(token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    resp.json().await.map_err(|e| e.to_string())
}

async fn fetch_userinfo(url: &str, access_token: &str) -> Result<Value, String> {
    let client = public_client(url).await?;
    let resp = client
        .get(url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    resp.json().await.map_err(|e| e.to_string())
}

/// Resolve `url`, refuse non-public targets (same policy as webhooks), and pin
/// DNS so a later rebinding cannot reach a private address. Redirects are off
/// so a 302 cannot hop past the check.
async fn public_client(url: &str) -> Result<reqwest::Client, String> {
    let addrs = ssrf::assert_public_url(url)
        .await
        .map_err(|e| e.to_string())?;
    let host = url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
        .ok_or_else(|| "url has no host".to_owned())?;
    pinned_client(&host, &addrs)
}

fn pinned_client(host: &str, addrs: &[SocketAddr]) -> Result<reqwest::Client, String> {
    let Some((first, rest)) = addrs.split_first() else {
        return Err("no vetted addresses to pin".to_owned());
    };
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .resolve(host, *first);
    if !rest.is_empty() {
        builder = builder.resolve_to_addrs(host, addrs);
    }
    builder.build().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::auth::PasswordPolicy;
    use crate::services::auth::config::AuthConfig;
    use crate::services::auth::oauth::OAuthProviders;

    fn config(trusted: &[&str]) -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            token_signing_key: [0; 32],
            session_ttl: Duration::from_secs(3600),
            access_token_ttl: Duration::from_secs(900),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: "http://localhost:3000".into(),
            trusted_origins: trusted.iter().map(|s| (*s).to_owned()).collect(),
            password_policy: PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    #[test]
    fn resolve_redirect_allows_console_relative_path() {
        let redirect = resolve_redirect(&config(&[]), Some("/console")).expect("relative");
        assert_eq!(redirect, "/console");
    }

    #[test]
    fn resolve_redirect_rejects_protocol_relative_and_untrusted() {
        assert!(resolve_redirect(&config(&[]), Some("//evil.example/x")).is_err());
        assert!(resolve_redirect(&config(&[]), Some("https://evil.example/steal")).is_err());
    }

    #[test]
    fn resolve_redirect_accepts_trusted_absolute() {
        let redirect = resolve_redirect(
            &config(&["https://app.example.com"]),
            Some("https://app.example.com/welcome"),
        )
        .expect("trusted");
        assert_eq!(redirect, "https://app.example.com/welcome");
    }

    #[test]
    fn email_domain_must_match_provider_list() {
        assert!(email_domain_allowed(
            "alice@acme.com",
            &["acme.com".to_owned()]
        ));
        assert!(!email_domain_allowed(
            "alice@other.com",
            &["acme.com".to_owned()]
        ));
        assert!(!email_domain_allowed("alice@acme.com", &[]));
    }
}
