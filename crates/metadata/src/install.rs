//! `POST /v1/metadata/setup` — one-shot installation.
//!
//! Bootstraps a fresh instance: verifies a short-lived console-issued `EdDSA`
//! JWT, creates the first admin user (+ credential account + API key), stamps
//! the `setup` table, and flips the in-process `SetupState` gate open. Once the
//! `setup` row is stamped the endpoint is permanently a 409 — it is
//! intentionally unresettable.
//!
//! Unlike the registry routes, this handler is mounted *outside* the
//! `require_setup`/`require_admin` layers (it must run before setup exists) and
//! authenticates via the install JWT rather than a session or API key.

use auth::{password, tokens};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use db::auth::{CreateAccount, CreateApiKey, CreateUser};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde_json::json;
use setup::{CompleteInstall, Setup};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use validation::rules::email as email_rule;
use validation::{Document, resource};

use crate::AppState;
use crate::error::ApiError;

const NAME_MAX: usize = 255;
const PASSWORD_MIN: usize = 8;

/// Expected issuer of the install JWT.
const EXPECTED_ISSUER: &str = "snaapi-console";
/// Expected `sub` claim — distinguishes install tokens from other console-issued
/// tokens (e.g. a hypothetical `"migrate"`).
const EXPECTED_SUBJECT: &str = "install";

/// Install verification config, seeded from the environment at startup.
///
/// Two independent mechanisms can authorize a `/setup` call:
///   - the console flow (`console_url` + `api_id`), which verifies an `EdDSA`
///     JWT against the console's JWKS, and
///   - a static `setup_token`, an operator-provided shared secret accepted as
///     the bearer credential — the standalone bootstrap path when no console is
///     reachable.
///
/// The endpoint is operable when *either* is configured; it returns 503
/// `setup_not_configured` only when neither is.
#[derive(Debug, Clone, Default)]
pub struct InstallConfig {
    /// Base URL of the management console. JWKS is fetched from
    /// `{console_url}/.well-known/jwks.json`. `None` disables the console flow.
    pub console_url: Option<String>,
    /// UUID identifying this API instance; must equal the JWT `aud` claim.
    /// `None` disables the console flow.
    pub api_id: Option<Uuid>,
    /// Static bootstrap token accepted as the install bearer credential, as an
    /// alternative to the console JWT. `None` disables the static-token path.
    pub setup_token: Option<String>,
}

impl InstallConfig {
    /// Load `SNAAPI_CONSOLE_URL`, `SNAAPI_API_ID`, and `SNAAPI_SETUP_TOKEN` from
    /// the environment. A malformed or missing value leaves the corresponding
    /// field `None`; if every field ends up `None` the endpoint returns 503
    /// `setup_not_configured`.
    pub fn from_env() -> Self {
        Self {
            console_url: std::env::var("SNAAPI_CONSOLE_URL")
                .ok()
                .map(|s| s.trim_end_matches('/').to_owned())
                .filter(|s| !s.is_empty()),
            api_id: std::env::var("SNAAPI_API_ID")
                .ok()
                .and_then(|s| Uuid::parse_str(s.trim()).ok()),
            setup_token: std::env::var("SNAAPI_SETUP_TOKEN")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SetupRequest {
    name: String,
    email: String,
    password: String,
}

/// Claims we assert on the install JWT. `iss`/`aud`/`exp` are enforced by the
/// `jsonwebtoken` validator; `sub` is checked manually below.
#[derive(Debug, Deserialize)]
struct InstallClaims {
    sub: String,
}

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    // 1. The endpoint needs at least one verification mechanism configured:
    //    the console flow, a static setup token, or both.
    let console = match (&state.install.console_url, state.install.api_id) {
        (Some(url), Some(id)) => Some((url.clone(), id)),
        _ => None,
    };
    if console.is_none() && state.install.setup_token.is_none() {
        return Err(ApiError::SetupNotConfigured);
    }

    // 2. Parse + validate the request body.
    let req: SetupRequest = serde_json::from_slice(&body)
        .map_err(|_| ApiError::BadRequest("request body must be valid JSON".to_owned()))?;
    let email = req.email.trim().to_lowercase();
    if email_rule(&email).is_err() {
        return Err(ApiError::BadRequest(
            "a valid `email` is required".to_owned(),
        ));
    }
    let name = req.name.trim().to_owned();
    if name.is_empty() {
        return Err(ApiError::BadRequest("`name` is required".to_owned()));
    }
    if name.chars().count() > NAME_MAX {
        return Err(ApiError::BadRequest(format!(
            "`name` must be at most {NAME_MAX} characters"
        )));
    }
    if req.password.len() < PASSWORD_MIN {
        return Err(ApiError::BadRequest(format!(
            "`password` must be at least {PASSWORD_MIN} characters"
        )));
    }

    // 3. Verify the install credential: a matching static setup token, or the
    //    console-issued install JWT.
    verify_install_token(&state, console.as_ref(), &headers).await?;

    // 4. Fast-path pre-check (no lock contention for the common "already
    //    installed" case).
    let setup = Setup::new(state.pool.clone());
    if setup.is_installed().await?.is_installed {
        return Err(ApiError::AlreadyInstalled);
    }

    // 5. Acquire the cluster-wide advisory lock. Concurrent callers block here.
    let mut guard = setup.lock().await.map_err(|err| {
        tracing::error!(error = %err, "failed to acquire setup advisory lock");
        ApiError::Internal
    })?;

    // 6. Re-check under the lock: a racing caller that won the lock first will
    //    have committed the setup row, which we see here — bail before creating
    //    any orphaned user rows.
    if guard.is_installed().await? {
        return Err(ApiError::AlreadyInstalled);
    }

    // 7. Create the first admin user.
    let user = match state
        .auth
        .users()
        .create(CreateUser {
            name: name.clone(),
            email: email.clone(),
            email_verified: Some(true),
            image: None,
            role: Some(state.auth.config.admin_role.clone()),
        })
        .await
    {
        Ok(user) => user,
        // A user already existing means setup effectively happened already.
        Err(db::Error::UniqueViolation { .. }) => return Err(ApiError::AlreadyInstalled),
        Err(err) => return Err(ApiError::Database(err)),
    };

    // 8. Store the password as a `credential` account, mirroring sign-up.
    let hashed = password::hash(&req.password).map_err(|err| {
        tracing::error!(error = %err, "password hashing failed during setup");
        ApiError::Internal
    })?;
    state
        .auth
        .accounts()
        .create(CreateAccount {
            user_id: user.id,
            account_id: user.id.to_string(),
            provider_id: "credential".to_owned(),
            password: Some(hashed),
            access_token: None,
            refresh_token: None,
            id_token: None,
            access_token_expires_at: None,
            refresh_token_expires_at: None,
            scope: None,
        })
        .await?;

    // 9. Mint the admin's API key. Plaintext is returned once in `meta.token`;
    //    the table stores only the hash.
    let api_key_plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
    let api_key_hash = tokens::hash_api_key(&api_key_plaintext);
    let api_key_start = Some(tokens::key_prefix_hint(&api_key_plaintext, 6));
    state
        .auth
        .api_keys()
        .create(CreateApiKey {
            user_id: user.id,
            name: Some("Setup Admin Token".to_owned()),
            prefix: Some(tokens::DEFAULT_API_KEY_PREFIX.to_owned()),
            start: api_key_start,
            key_hash: api_key_hash,
            config_id: None,
            expires_at: None,
            permissions: None,
            metadata: None,
            rate_limit_enabled: None,
            rate_limit_max: None,
            rate_limit_time_window: None,
        })
        .await?;

    // 10. Stamp the setup row and commit, releasing the lock. `api_name`/
    //     `api_description` aren't in the install payload (the `name` field is
    //     the admin person's name, not the API's), so they stay NULL.
    guard
        .complete(CompleteInstall {
            installed_by: user.id,
            installed_version: env!("CARGO_PKG_VERSION").to_owned(),
            api_name: None,
            api_description: None,
        })
        .await?;

    // 11. Open the `/v1/metadata` gate in-process so the very next request
    //     doesn't have to re-probe the database.
    state.setup.mark_ready();

    // 12. Return the new admin plus the plaintext token (shown exactly once).
    let doc = Document::new(resource("user", user.id, &user))
        .with_meta(json!({ "token": api_key_plaintext }));
    Ok(doc.into_response_with(StatusCode::CREATED))
}

/// Verify the bearer install credential. First the static setup token (when
/// configured): a constant-time, hashed match short-circuits to success.
/// Otherwise — when the console is configured — the bearer is verified as an
/// `EdDSA` install JWT against the console's JWKS. Any failure — missing header,
/// wrong algorithm, bad signature, wrong issuer/audience/subject, expiry, or a
/// mismatched static token — collapses to [`ApiError::InvalidInstallToken`] so
/// a caller can't probe which check tripped.
async fn verify_install_token(
    state: &AppState,
    console: Option<&(String, Uuid)>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    let token = bearer_token(headers).ok_or(ApiError::InvalidInstallToken)?;

    // Static setup-token path: accept an operator-provided token without
    // contacting the console. Hash both sides (fixed length, regardless of the
    // token's length) and compare in constant time to avoid timing leaks.
    if let Some(expected) = &state.install.setup_token {
        let provided = tokens::hash_api_key(&token);
        let expected = tokens::hash_api_key(expected);
        if bool::from(provided.as_bytes().ct_eq(expected.as_bytes())) {
            return Ok(());
        }
    }

    // Otherwise fall back to the console JWT flow when it's configured.
    let Some((console_url, api_id)) = console else {
        return Err(ApiError::InvalidInstallToken);
    };
    let api_id = *api_id;

    // Read the unverified header to pick the signing key by `kid`.
    let header = decode_header(&token).map_err(|_| ApiError::InvalidInstallToken)?;
    let kid = header.kid.ok_or(ApiError::InvalidInstallToken)?;

    let jwks_url = format!("{console_url}/.well-known/jwks.json");
    let resp = state.auth.http.get(&jwks_url).send().await.map_err(|err| {
        tracing::warn!(error = %err, url = %jwks_url, "install JWKS fetch failed");
        ApiError::InvalidInstallToken
    })?;
    if !resp.status().is_success() {
        tracing::warn!(status = %resp.status(), url = %jwks_url, "install JWKS returned non-2xx");
        return Err(ApiError::InvalidInstallToken);
    }
    let jwks: JwkSet = resp.json().await.map_err(|err| {
        tracing::warn!(error = %err, "install JWKS is not valid JSON");
        ApiError::InvalidInstallToken
    })?;

    let jwk = jwks.find(&kid).ok_or(ApiError::InvalidInstallToken)?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| ApiError::InvalidInstallToken)?;

    // EdDSA only — rejects HS256/RS256/etc. via the algorithm allow-list.
    let mut validation = Validation::new(Algorithm::EdDSA);
    validation.set_issuer(&[EXPECTED_ISSUER]);
    validation.set_audience(&[api_id.to_string()]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);

    let data = decode::<InstallClaims>(&token, &key, &validation)
        .map_err(|_| ApiError::InvalidInstallToken)?;

    if data.claims.sub != EXPECTED_SUBJECT {
        return Err(ApiError::InvalidInstallToken);
    }

    Ok(())
}

/// Extract a `Bearer <token>` value from the `Authorization` header.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
