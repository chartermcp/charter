//! Org-scoped OIDC authorize/callback for Pro SSO.

use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{PrivateCookieJar, SignedCookieJar};
use chrono::Utc;
use kernel::db::auth::{Accounts, CreateAccount, CreateSession, CreateUser, Users};
use kernel::db::{CreateMember, Members, OrgRole, SsoProviderRow, SsoProviders};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::types::{bad_request, server_error};
use crate::handlers::auth::session_duration;
use crate::jobs::ssrf;
use crate::services::auth::config::AuthConfig;
use crate::services::auth::cookies;
use crate::services::auth::oauth::pkce;
use crate::services::auth::oauth::state as oauth_state;
use crate::services::auth::oauth::state::OAuthStateCookie;
use crate::services::auth::tokens;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub(crate) struct AuthorizeQuery {
    domain: Option<String>,
    org_id: Option<Uuid>,
    #[serde(rename = "callbackURL")]
    callback_url: Option<String>,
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

pub(crate) async fn authorize(
    State(state): State<AppState>,
    state_jar: PrivateCookieJar,
    Query(query): Query<AuthorizeQuery>,
) -> Response {
    let provider = match resolve_provider(&state, &query).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let redirect_to = match resolve_redirect(state.auth().config(), query.callback_url.as_deref()) {
        Ok(url) => url,
        Err(detail) => return bad_request(detail),
    };
    let discovery = match fetch_discovery(&provider.issuer).await {
        Ok(d) => d,
        Err(err) => return bad_request(&format!("oidc discovery failed: {err}")),
    };
    let verifier = pkce::random_verifier();
    let challenge = pkce::s256_challenge(&verifier);
    let csrf = tokens::random_session_token();
    let redirect_uri = format!(
        "{}/api/orgs/sso/callback",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let Ok(mut location) = url::Url::parse(&discovery.authorization) else {
        return bad_request("invalid authorization_endpoint");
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
    let cookie = OAuthStateCookie {
        provider: format!("oidc:{}", provider.org_id),
        csrf,
        pkce_verifier: verifier,
        redirect_to,
    };
    let secure = state.auth().config().cookie_secure;
    let state_jar = oauth_state::set_state(state_jar, &cookie, secure);
    (
        StatusCode::FOUND,
        [(header::LOCATION, location.to_string())],
        state_jar,
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[expect(clippy::too_many_lines)]
pub(crate) async fn callback(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    state_jar: PrivateCookieJar,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let secure = state.auth().config().cookie_secure;
    if query.error.is_some() {
        drop(oauth_state::clear_state(state_jar, secure));
        return bad_request("identity provider returned an error");
    }
    let (Some(code), Some(csrf)) = (query.code.as_deref(), query.state.as_deref()) else {
        drop(oauth_state::clear_state(state_jar, secure));
        return bad_request("missing code or state");
    };
    let Some(cookie) = oauth_state::read_state(&state_jar) else {
        return bad_request("missing oauth state cookie");
    };
    if cookie.csrf != csrf {
        drop(oauth_state::clear_state(state_jar, secure));
        return bad_request("state mismatch");
    }
    let Some(org_id) = cookie
        .provider
        .strip_prefix("oidc:")
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        drop(oauth_state::clear_state(state_jar, secure));
        return bad_request("invalid sso state");
    };
    let provider = match SsoProviders::new(state.db()).get_for_org(org_id).await {
        Ok(Some(p)) if p.enabled => p,
        Ok(_) => {
            drop(oauth_state::clear_state(state_jar, secure));
            return bad_request("sso is not enabled for this organization");
        }
        Err(err) => return server_error(&err),
    };
    let discovery = match fetch_discovery(&provider.issuer).await {
        Ok(d) => d,
        Err(err) => return bad_request(&format!("oidc discovery failed: {err}")),
    };
    let redirect_uri = format!(
        "{}/api/orgs/sso/callback",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let token_json = match exchange_code(
        &discovery.token,
        &provider.client_id,
        &provider.client_secret,
        code,
        &redirect_uri,
        &cookie.pkce_verifier,
    )
    .await
    {
        Ok(v) => v,
        Err(err) => return bad_request(&format!("token exchange failed: {err}")),
    };
    let access_token = token_json
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if access_token.is_empty() {
        return bad_request("token response missing access_token");
    }
    let profile = match fetch_userinfo(&discovery.userinfo, access_token).await {
        Ok(p) => p,
        Err(err) => return bad_request(&format!("userinfo failed: {err}")),
    };
    let email = profile
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if email.is_empty() {
        return bad_request("userinfo missing email");
    }
    let email_verified = profile
        .get("email_verified")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !email_verified {
        return bad_request("identity provider did not verify the email address");
    }
    if !email_domain_allowed(&email, &provider.domains) {
        return bad_request("email domain is not allowed for this sso provider");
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
            Ok(None) => return server_error(&"sso account user missing"),
            Err(err) => return server_error(&err),
        },
        Ok(None) => {
            let user = match users.find_by_email(&email).await {
                Ok(Some(existing)) => {
                    // Org-controlled IdPs must not escalate into operators, or
                    // claim unverified addresses the way social OAuth refuses.
                    if existing.is_admin() {
                        return bad_request("cannot link sso to an operator account");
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
                    Err(err) => return server_error(&err),
                },
                Err(err) => return server_error(&err),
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
                return server_error(&err);
            }
            user
        }
        Err(err) => return server_error(&err),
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
        return server_error(&err);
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
        return server_error(&err);
    }

    // Re-check at callback so a stale cookie cannot open-redirect after login.
    let redirect_to = match resolve_redirect(state.auth().config(), Some(&cookie.redirect_to)) {
        Ok(url) => url,
        Err(detail) => return bad_request(detail),
    };

    let jar = cookies::set_session(jar, session_token, expires_at, secure);
    let state_jar = oauth_state::clear_state(state_jar, secure);
    (
        StatusCode::FOUND,
        [(header::LOCATION, redirect_to)],
        jar,
        state_jar,
    )
        .into_response()
}

async fn resolve_provider(
    state: &AppState,
    query: &AuthorizeQuery,
) -> Result<SsoProviderRow, Box<Response>> {
    if let Some(org_id) = query.org_id {
        return match SsoProviders::new(state.db()).get_for_org(org_id).await {
            Ok(Some(p)) if p.enabled => Ok(p),
            Ok(_) => Err(Box::new(bad_request(
                "sso is not enabled for this organization",
            ))),
            Err(err) => Err(Box::new(server_error(&err))),
        };
    }
    let domain = query
        .domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Box::new(bad_request("domain or org_id is required")))?;
    match SsoProviders::new(state.db())
        .find_by_email_domain(domain)
        .await
    {
        Ok(Some(p)) => Ok(p),
        Ok(None) => Err(Box::new(bad_request("no sso provider for that domain"))),
        Err(err) => Err(Box::new(server_error(&err))),
    }
}

/// Same trusted-origin rule as social OAuth, plus same-site relative paths
/// (`/console`) so the console default works without an absolute URL.
fn resolve_redirect(config: &AuthConfig, requested: Option<&str>) -> Result<String, &'static str> {
    let Some(url) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok("/console".to_owned());
    };
    if is_safe_relative_path(url) {
        return Ok(url.to_owned());
    }
    if config.is_trusted_origin(url) {
        Ok(url.to_owned())
    } else {
        Err("callbackURL not in trusted origins")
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
