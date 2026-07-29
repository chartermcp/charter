//! Install service: bootstraps a fresh instance (verify credential, create the
//! first admin + credential account + API key, stamp the `setup` table). Ported
//! from `crates/api/src/services/install.rs`; per D2 the canonical
//! [`InstallConfig`] + [`is_installed`] now live here and `api` re-exports them
//! via `pub use server::{InstallConfig, is_installed}`.
//!
//! The thin `setup`-table store (probe + advisory-lock stamp) lives here too —
//! it's only ever exercised by the install flow and the `require_setup` gate.
//! Unlike `api`, there is no `AuthService`: the service borrows the crate's
//! [`AuthState`] bundle directly (`users`/`accounts`/`api_keys` repositories +
//! the shared `reqwest::Client` for the JWKS fetch).

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use db::Pool;
use db::auth::{CreateAccount, CreateApiKey, CreateUser, UserRow};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use uuid::Uuid;
use validation::ErrorDocument;
use validation::rules::email as email_rule;

use crate::services::auth::AuthState;
use crate::services::auth::{password, tokens};

/// Cluster-wide advisory-lock key serializing concurrent install attempts. The
/// constant spells `SNAPSETP` in ASCII; the bit pattern is reinterpreted as
/// `i64` because that's the type Postgres' `pg_advisory_*` functions take.
#[allow(clippy::cast_possible_wrap)] // deliberate bit-pattern reinterpretation
const ADVISORY_LOCK_KEY: i64 = 0x534E_4150_5345_5450_u64 as i64;

/// SQL predicate for "the install has completed" — the singleton `setup` row
/// exists with `installed_at` stamped. A row with only `started_at` set, or no
/// row at all, is not installed.
const INSTALLED_EXISTS: &str = "SELECT EXISTS(SELECT 1 FROM setup WHERE installed_at IS NOT NULL)";

/// Probe whether the instance has completed setup. The `require_setup` gate
/// calls this on every request to a gated route, and `charter serve` calls it
/// once at startup for first-run guidance.
pub async fn is_installed(pool: &Pool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(INSTALLED_EXISTS)
        .fetch_one(pool)
        .await
}

/// Expected issuer of the install JWT.
const EXPECTED_ISSUER: &str = "charter-console";
/// Expected `sub` claim — distinguishes install tokens from other
/// console-issued tokens (e.g. a hypothetical `"migrate"`).
const EXPECTED_SUBJECT: &str = "install";

const NAME_MAX: usize = 255;
const PASSWORD_MIN: usize = 8;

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
    /// Load `CHARTER_CONSOLE_URL`, `CHARTER_API_ID`, and `CHARTER_SETUP_TOKEN`
    /// from the environment. A malformed or missing value leaves the
    /// corresponding field `None`; if every field ends up `None` the endpoint
    /// returns 503 `setup_not_configured`.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            console_url: std::env::var("CHARTER_CONSOLE_URL")
                .ok()
                .map(|s| s.trim_end_matches('/').to_owned())
                .filter(|s| !s.is_empty()),
            api_id: std::env::var("CHARTER_API_ID")
                .ok()
                .and_then(|s| Uuid::parse_str(s.trim()).ok()),
            setup_token: std::env::var("CHARTER_SETUP_TOKEN")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
        }
    }
}

/// Errors surfaced by the install flow. Each renders a JSON:API error document
/// with the lowercase `code` values the install wire contract established in
/// `api` (`setup_not_configured` / `bad_request` / `invalid_install_token` /
/// `already_installed`), so `POST /v1/metadata/setup` behaves identically
/// whether served by `api` or `server`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum InstallError {
    #[error("{0}")]
    BadRequest(String),

    #[error("the api has already been installed")]
    AlreadyInstalled,

    #[error("invalid or missing install token")]
    InvalidInstallToken,

    #[error("the install endpoint is not configured")]
    SetupNotConfigured,

    #[error("database error: {0}")]
    Database(#[from] db::Error),

    #[error("setup error: {0}")]
    Setup(#[from] sqlx::Error),

    #[error("an internal error occurred")]
    Internal,
}

impl IntoResponse for InstallError {
    fn into_response(self) -> Response {
        // A generic 500 whose real cause is logged, never returned. Shared by
        // the DB/setup-store/internal variants.
        let internal = |detail: String| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal Server Error",
                detail,
            )
        };
        let (status, code, title, detail) = match self {
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, "bad_request", "Bad Request", msg),
            Self::AlreadyInstalled => (
                StatusCode::CONFLICT,
                "already_installed",
                "Conflict",
                Self::AlreadyInstalled.to_string(),
            ),
            Self::InvalidInstallToken => (
                StatusCode::UNAUTHORIZED,
                "invalid_install_token",
                "Unauthorized",
                Self::InvalidInstallToken.to_string(),
            ),
            Self::SetupNotConfigured => (
                StatusCode::SERVICE_UNAVAILABLE,
                "setup_not_configured",
                "Service Unavailable",
                Self::SetupNotConfigured.to_string(),
            ),
            Self::Database(err) => {
                tracing::error!(error = %err, "install database error");
                internal("an internal error occurred".to_owned())
            }
            Self::Setup(err) => {
                tracing::error!(error = %err, "install setup-store error");
                internal("an internal error occurred".to_owned())
            }
            Self::Internal => internal("an internal error occurred".to_owned()),
        };
        ErrorDocument::single(status, code, title, detail).into_response_with(status)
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

/// Service that performs the one-shot install. Composes the crate's
/// [`AuthState`] (users/accounts/api-keys repositories + the shared HTTP
/// client), the `setup` table (over `Pool`), and the [`InstallConfig`].
#[derive(Clone)]
pub(crate) struct InstallService {
    auth: AuthState,
    pool: Pool,
    install: InstallConfig,
}

impl InstallService {
    pub(crate) const fn new(auth: AuthState, pool: Pool, install: InstallConfig) -> Self {
        Self {
            auth,
            pool,
            install,
        }
    }

    /// Run the one-shot install: verify the credential, create the first admin
    /// user (+ credential account + API key), and stamp the `setup` table.
    /// Stamping is what opens the gate — the next request to a gated route
    /// probes the table and passes. Returns the new admin row plus the plaintext
    /// API key (shown exactly once) for the handler to format into the 201
    /// response.
    pub(crate) async fn install(
        &self,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(UserRow, String), InstallError> {
        // 1. The endpoint needs at least one verification mechanism configured:
        //    the console flow, a static setup token, or both.
        let console = match (&self.install.console_url, self.install.api_id) {
            (Some(url), Some(id)) => Some((url.clone(), id)),
            _ => None,
        };
        if console.is_none() && self.install.setup_token.is_none() {
            return Err(InstallError::SetupNotConfigured);
        }

        // 2. Parse + validate the request body.
        let req: SetupRequest = serde_json::from_slice(body)
            .map_err(|_| InstallError::BadRequest("request body must be valid JSON".to_owned()))?;
        let email = req.email.trim().to_lowercase();
        if email_rule(&email).is_err() {
            return Err(InstallError::BadRequest(
                "a valid `email` is required".to_owned(),
            ));
        }
        let name = req.name.trim().to_owned();
        if name.is_empty() {
            return Err(InstallError::BadRequest("`name` is required".to_owned()));
        }
        if name.chars().count() > NAME_MAX {
            return Err(InstallError::BadRequest(format!(
                "`name` must be at most {NAME_MAX} characters"
            )));
        }
        if req.password.len() < PASSWORD_MIN {
            return Err(InstallError::BadRequest(format!(
                "`password` must be at least {PASSWORD_MIN} characters"
            )));
        }

        // 3. Verify the install credential: a matching static setup token, or
        //    the console-issued install JWT.
        self.verify_install_token(console.as_ref(), headers).await?;

        // 4. Fast-path pre-check (no lock contention for the common "already
        //    installed" case).
        if is_installed(&self.pool).await? {
            return Err(InstallError::AlreadyInstalled);
        }

        // 5. Begin a transaction and take the cluster-wide advisory lock.
        //    Concurrent callers block here until the holder's transaction ends.
        //    `pg_advisory_xact_lock` releases on commit/rollback/drop — a
        //    session lock would leak, since sqlx returns the connection to the
        //    pool without closing it.
        let mut tx = self.pool.begin().await.map_err(|err| {
            tracing::error!(error = %err, "failed to begin setup transaction");
            InstallError::Internal
        })?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ADVISORY_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "failed to acquire setup advisory lock");
                InstallError::Internal
            })?;

        // 6. Re-check under the lock: a racing caller that won the lock first
        //    will have committed the setup row, which we see here — bail before
        //    creating any orphaned user rows.
        if sqlx::query_scalar::<_, bool>(INSTALLED_EXISTS)
            .fetch_one(&mut *tx)
            .await?
        {
            return Err(InstallError::AlreadyInstalled);
        }

        // 7. Create the first admin user.
        let user = match self
            .auth
            .users()
            .create(CreateUser {
                name: name.clone(),
                email: email.clone(),
                email_verified: Some(true),
                image: None,
                role: Some(self.auth.config().admin_role.clone()),
            })
            .await
        {
            Ok(user) => user,
            // A user already existing means setup effectively happened already.
            Err(db::Error::UniqueViolation { .. }) => return Err(InstallError::AlreadyInstalled),
            Err(err) => return Err(InstallError::Database(err)),
        };

        // 8. Store the password as a `credential` account, mirroring sign-up.
        let hashed = password::hash(&req.password).map_err(|err| {
            tracing::error!(error = %err, "password hashing failed during setup");
            InstallError::Internal
        })?;
        self.auth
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

        // 9. Mint the admin's API key. Plaintext is returned once in
        //    `meta.token`; the table stores only the hash.
        let api_key_plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let api_key_hash = tokens::hash_api_key(&api_key_plaintext);
        let api_key_start = Some(tokens::key_prefix_hint(&api_key_plaintext, 6));
        self.auth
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

        // 10. Stamp the setup row and commit, releasing the lock. `ON CONFLICT
        //     DO NOTHING` backstops the `_setup_singleton` unique index; the
        //     advisory lock plus the in-lock re-check are the primary
        //     serialization.
        sqlx::query(
            "INSERT INTO setup (started_at, installed_at, installed_by, installed_version) \
             VALUES (CURRENT_DATE, CURRENT_DATE, $1, $2) \
             ON CONFLICT DO NOTHING",
        )
        .bind(user.id)
        .bind(env!("CARGO_PKG_VERSION"))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        // 11. Hand the new admin plus the plaintext token (shown exactly once)
        //     back to the handler to format. The committed `setup` row above is
        //     what opens the gate for subsequent requests.
        Ok((user, api_key_plaintext))
    }

    /// Verify the bearer install credential. First the static setup token (when
    /// configured): a constant-time, hashed match short-circuits to success.
    /// Otherwise — when the console is configured — the bearer is verified as an
    /// `EdDSA` install JWT against the console's JWKS. Any failure — missing
    /// header, wrong algorithm, bad signature, wrong issuer/audience/subject,
    /// expiry, or a mismatched static token — collapses to
    /// [`InstallError::InvalidInstallToken`] so a caller can't probe which check
    /// tripped.
    async fn verify_install_token(
        &self,
        console: Option<&(String, Uuid)>,
        headers: &HeaderMap,
    ) -> Result<(), InstallError> {
        let token = bearer_token(headers).ok_or(InstallError::InvalidInstallToken)?;

        // Static setup-token path: accept an operator-provided token without
        // contacting the console. Hash both sides (fixed length, regardless of
        // the token's length) and compare in constant time to avoid timing
        // leaks.
        if let Some(expected) = &self.install.setup_token {
            let provided = tokens::hash_api_key(&token);
            let expected = tokens::hash_api_key(expected);
            if bool::from(provided.as_bytes().ct_eq(expected.as_bytes())) {
                return Ok(());
            }
        }

        // Otherwise fall back to the console JWT flow when it's configured.
        let Some((console_url, api_id)) = console else {
            return Err(InstallError::InvalidInstallToken);
        };
        let api_id = *api_id;

        // Read the unverified header to pick the signing key by `kid`.
        let header = decode_header(&token).map_err(|_| InstallError::InvalidInstallToken)?;
        let kid = header.kid.ok_or(InstallError::InvalidInstallToken)?;

        let jwks_url = format!("{console_url}/.well-known/jwks.json");
        let resp = self.auth.http.get(&jwks_url).send().await.map_err(|err| {
            tracing::warn!(error = %err, url = %jwks_url, "install JWKS fetch failed");
            InstallError::InvalidInstallToken
        })?;
        if !resp.status().is_success() {
            tracing::warn!(status = %resp.status(), url = %jwks_url, "install JWKS returned non-2xx");
            return Err(InstallError::InvalidInstallToken);
        }
        let jwks: JwkSet = resp.json().await.map_err(|err| {
            tracing::warn!(error = %err, "install JWKS is not valid JSON");
            InstallError::InvalidInstallToken
        })?;

        let jwk = jwks.find(&kid).ok_or(InstallError::InvalidInstallToken)?;
        let key = DecodingKey::from_jwk(jwk).map_err(|_| InstallError::InvalidInstallToken)?;

        // EdDSA only — rejects HS256/RS256/etc. via the algorithm allow-list.
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_issuer(&[EXPECTED_ISSUER]);
        validation.set_audience(&[api_id.to_string()]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);

        let data = decode::<InstallClaims>(&token, &key, &validation)
            .map_err(|_| InstallError::InvalidInstallToken)?;

        if data.claims.sub != EXPECTED_SUBJECT {
            return Err(InstallError::InvalidInstallToken);
        }

        Ok(())
    }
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
