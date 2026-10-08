//! Server-facing access-token helpers built on [`kernel::access_token`].

use chrono::{DateTime, Utc};
use kernel::access_token::{AuthMethodClaim, MintInput};
use kernel::db::auth::{SessionRow, UserRow};
use uuid::Uuid;

pub(crate) use kernel::access_token::{
    DEFAULT_ACCESS_TOKEN_TTL_SECS, derive_token_key, key_from_bytes, looks_like_access_token, mint,
    verify,
};

use crate::services::auth::AuthState;
use crate::services::auth::error::AuthError;

/// Mint a session-backed access token for `user` / `session`.
pub(crate) fn mint_session_access(
    auth: &AuthState,
    user: &UserRow,
    session: &SessionRow,
) -> Result<(String, DateTime<Utc>), AuthError> {
    mint_access(auth, user, AuthMethodClaim::Session, None, Some(session.id))
}

/// Mint an API-key-backed access token.
pub(crate) fn mint_api_key_access(
    auth: &AuthState,
    user: &UserRow,
    key_id: Uuid,
) -> Result<(String, DateTime<Utc>), AuthError> {
    mint_access(auth, user, AuthMethodClaim::ApiKey, Some(key_id), None)
}

fn mint_access(
    auth: &AuthState,
    user: &UserRow,
    amr: AuthMethodClaim,
    kid: Option<Uuid>,
    sid: Option<Uuid>,
) -> Result<(String, DateTime<Utc>), AuthError> {
    let key = key_from_bytes(auth.token_signing_key().as_slice()).map_err(|err| {
        tracing::error!(error = %err, "invalid TOKEN_SIGNING_KEY");
        AuthError::Password
    })?;
    let access = mint(
        &key,
        auth.config().access_token_ttl,
        &MintInput {
            user_id: user.id,
            role: user.role.as_deref(),
            label: user.name.as_str(),
            token_version: user.token_version,
            amr,
            kid,
            sid,
        },
    )
    .map_err(|err| {
        tracing::error!(error = %err, "failed to mint access token");
        AuthError::Password
    })?;
    let expires_at = Utc::now()
        + chrono::Duration::seconds(
            i64::try_from(auth.config().access_token_ttl.as_secs()).unwrap_or(i64::MAX),
        );
    Ok((access, expires_at))
}
