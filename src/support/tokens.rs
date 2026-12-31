//! Access tokens: signed PASETO `v4.local` strings backed by a revocable `_tokens` row.
//!
//! A request pays for the signature check (no I/O) and one cache read. Only a cache miss touches
//! the database, and revoking a token forgets its cache entry so it stops working at once.

use std::time::Duration;

use laravel::cache;
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::{Uuid, uuid7};
use laravel::time::Timestamp;
use pasetors::claims::{Claims, ClaimsValidationRules};
use pasetors::keys::SymmetricKey;
use pasetors::token::UntrustedToken;
use pasetors::version4::V4;
use pasetors::{Local, local};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::charter::Charter;
use crate::models::{AccessToken, User};
use crate::support::authz;

const ISSUER: &str = "charter";

/// Who a valid token speaks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub token_id: Uuid,
    pub user_id: Uuid,
    pub roles: Vec<RoleRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::FromRow)]
pub struct RoleRef {
    pub id: Uuid,
    pub name: String,
}

impl Principal {
    /// Who the token middleware authenticated.
    pub fn of(request: &Request) -> laravel::Result<&Self> {
        request
            .extension::<Self>()
            .ok_or_else(|| laravel::Error::msg("the token middleware did not run"))
    }

    pub fn claims(&self) -> authz::Claims {
        authz::Claims {
            id: Some(self.user_id.to_string()),
        }
    }

    /// The role ids in a stable order, so equal role sets compare equal.
    pub fn role_ids(&self) -> Vec<Uuid> {
        let mut ids = self.roles.iter().map(|role| role.id).collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

pub struct IssuedToken {
    pub token: String,
    pub record: AccessToken,
}

#[derive(db::FromRow)]
struct TokenRow {
    id: Uuid,
    user_id: Uuid,
    #[db(json)]
    roles: Vec<RoleRef>,
}

/// Issue a token that lives for `ttl_seconds`, or for `CHARTER_TOKEN_TTL` when `None`.
pub async fn issue(user: &User, name: &str, ttl_seconds: Option<i64>) -> laravel::Result<IssuedToken> {
    let name = name.trim();

    if name.is_empty() || name.chars().count() > 100 {
        return Err(laravel::Error::msg("token name must be 1 to 100 characters"));
    }

    let (lifetime, expires_at) = expiry(ttl_seconds)?;

    let roles = user
        .live_roles()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<Vec<_>>();

    let id = uuid7();
    let token = sign(id, user.id, &roles, lifetime)?;

    let record = create!(AccessToken {
        id: id,
        user_id: user.id,
        name: name.to_string(),
        expires_at: expires_at,
        revoked_at: None::<Timestamp>,
        created_at: laravel::now(),
        updated_at: laravel::now(),
    })
    .await?;

    Ok(IssuedToken { token, record })
}

fn expiry(ttl_seconds: Option<i64>) -> laravel::Result<(Duration, Timestamp)> {
    let ttl_seconds = ttl_seconds.unwrap_or_else(|| laravel::config().section::<Charter>().token_ttl);

    let lifetime = u64::try_from(ttl_seconds)
        .ok()
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
        .ok_or_else(|| laravel::Error::msg("token lifetime must be a positive number of seconds"))?;

    let expires_at = laravel::now()
        .timestamp()
        .checked_add(lifetime)
        .map_err(|_| laravel::Error::msg("token lifetime is too long"))?;

    Ok((lifetime, expires_at))
}

/// The principal behind a bearer token, or `None` when it is forged, expired or revoked.
pub async fn authenticate(raw: &str) -> laravel::Result<Option<Principal>> {
    let Some(token_id) = verify(raw) else {
        return Ok(None);
    };

    let key = cache_key(token_id);

    if let Some(principal) = cache::get::<Principal>(&key).await? {
        return Ok(Some(principal));
    }

    let Some(principal) = lookup(token_id).await? else {
        return Ok(None);
    };

    cache::put(&key, &principal, cache_ttl().seconds()).await?;

    Ok(Some(principal))
}

pub async fn revoke(id: Uuid) -> laravel::Result<AccessToken> {
    let mut token = AccessToken::query()
        .filter(AccessToken::id.eq(id))
        .first_or_fail()
        .await?;

    if token.revoked_at.is_none() {
        update!(token {
            revoked_at: Some(laravel::now().timestamp()),
            updated_at: laravel::now(),
        })
        .await?;
    }

    cache::forget(&cache_key(id)).await?;

    Ok(token)
}

/// Drop cached principals once the current transaction commits, so role changes apply to the
/// next request.
pub async fn forget_user(user_id: Uuid) -> laravel::Result<()> {
    let deferred = db::in_transaction()?;

    db::after_commit(async move || match forget_cached(user_id).await {
        // A failed after-commit callback would cancel the ones queued behind it...
        Err(error) if deferred => {
            tracing::error!(%user_id, %error, "could not forget cached access tokens");
            Ok(())
        }
        result => result,
    })
    .await
}

async fn forget_cached(user_id: Uuid) -> laravel::Result<()> {
    let ids = AccessToken::query()
        .filter(AccessToken::user_id.eq(user_id) & AccessToken::revoked_at.is_null())
        .pluck(AccessToken::id)
        .await?;

    for id in ids {
        cache::forget(&cache_key(id)).await?;
    }

    Ok(())
}

async fn lookup(token_id: Uuid) -> laravel::Result<Option<Principal>> {
    let now = laravel::now().timestamp();

    let row = db::query!(
        "SELECT t.id, t.user_id, \
         COALESCE(json_agg(json_build_object('id', r.id, 'name', r.name)) FILTER (WHERE r.id IS NOT NULL), '[]'::json) AS roles \
         FROM _tokens t \
         LEFT JOIN _role_user ru ON ru.user_id = t.user_id \
         LEFT JOIN _roles r ON r.id = ru.role_id AND r.deleted_at IS NULL \
         WHERE t.id = {token_id} AND t.revoked_at IS NULL AND t.expires_at > {now} \
         GROUP BY t.id, t.user_id"
    )
    .select_one_as::<TokenRow>()
    .await?;

    Ok(row.map(|row| Principal {
        token_id: row.id,
        user_id: row.user_id,
        roles: row.roles,
    }))
}

fn verify(raw: &str) -> Option<Uuid> {
    // INTENTIONAL: a missing key, bad signature, or malformed claims means the token is unusable.
    let key = signing_key().ok()?;
    let untrusted = UntrustedToken::<Local, V4>::try_from(raw).ok()?;

    let mut rules = ClaimsValidationRules::new();
    rules.validate_issuer_with(ISSUER);

    let trusted = local::decrypt(&key, &untrusted, &rules, None, None).ok()?;

    trusted.payload_claims()?.get_claim("jti")?.as_str()?.parse().ok()
}

fn sign(id: Uuid, user_id: Uuid, roles: &[String], lifetime: Duration) -> laravel::Result<String> {
    let sign_error = |error: pasetors::errors::Error| laravel::Error::msg(error.to_string());

    let mut claims = Claims::new_expires_in(&lifetime).map_err(sign_error)?;
    claims.issuer(ISSUER).map_err(sign_error)?;
    claims.subject(&user_id.to_string()).map_err(sign_error)?;
    claims.token_identifier(&id.to_string()).map_err(sign_error)?;
    claims.add_additional("roles", json!(roles)).map_err(sign_error)?;

    local::encrypt(&signing_key()?, &claims, None, None).map_err(sign_error)
}

fn signing_key() -> laravel::Result<SymmetricKey<V4>> {
    let config = laravel::config();
    let secret = config
        .section::<Charter>()
        .token_key
        .clone()
        .or_else(|| config.app.key.clone())
        .ok_or_else(|| laravel::Error::msg("set CHARTER_TOKEN_KEY or APP_KEY to sign access tokens"))?;

    let digest = Sha256::digest([b"charter.access-token:".as_slice(), secret.as_bytes()].concat());

    SymmetricKey::<V4>::from(&digest).map_err(|error| laravel::Error::msg(error.to_string()))
}

fn cache_key(token_id: Uuid) -> String {
    format!("charter:token:{token_id}")
}

fn cache_ttl() -> i64 {
    laravel::config().section::<Charter>().token_cache_ttl
}
